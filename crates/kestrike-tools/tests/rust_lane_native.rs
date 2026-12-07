//! Cases of the native install script `crates/spdk-sys/native/install.sh` and of the lineage check
//! of the lane's `preflight`. Each case builds a stand-in install under a [`Lane`]'s scratch
//! directory with [`native_install`]. A start of the install script's `measure` takes the test
//! process's own environment through [`bounded`], and so do `cc`, `ar` and `uname`; every other
//! start of the install script or of the lane script takes the lane's environment through
//! [`Lane::run`] or [`Lane::run_within`]. The cases need `cc`, `ar`, `readelf` and `nproc` on
//! `PATH`, and each record's target line names the machine `uname -m` prints.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use regex::Regex;
use sha2::{Digest, Sha256};

use crate::pre_push_checks::push::{Run, top};
use crate::restart::{bounded, executable};
use crate::rust_lane::{LIMIT, Lane};

/// The digest the scratch crate's `native/header-digest.sh` prints for every install.
const HEADER_DIGEST: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// The limit of a lane run. [`LIMIT`] bounds each start of the install script, `cc`, `ar` and
/// `uname`.
const PREFLIGHT: Duration = Duration::from_secs(120);

const INSTALL: &str = "crates/spdk-sys/native/install.sh";
const SCRIPT: &str = "scripts/rust-lane.sh";
const ARCHIVES: [&str; 2] = ["libspdk_nvme.a", "librte_eal.a"];

/// The flags of every record the cases write, behind `Target: <machine>-unknown-linux-gnu. `.
const FLAGS: &str = "Flags: -I/elsewhere/include -include rte_config.h -march=stub -mrtm -Inative";

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("the stream is UTF-8")
}

fn made(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn written(path: &Path, contents: impl AsRef<[u8]>) {
    fs::write(path, contents).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `ran` runs `program` with `args` in the test process's environment under [`LIMIT`] and panics
/// unless it exits 0. It returns the standard output.
fn ran(program: &str, args: &[&OsStr]) -> String {
    let mut command = Command::new(program);
    command.args(args);
    let output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{program} {args:?}: {}: {stderr}",
        output.status
    );
    text(output.stdout)
}

fn machine() -> String {
    ran("uname", &[OsStr::new("-m")]).trim_end().to_owned()
}

/// `pin` panics unless `lane.command("bash")` sets `name` to a UTF-8 value.
fn pin(lane: &Lane, name: &str) -> String {
    let command = lane.command("bash");
    let value = command
        .get_envs()
        .find(|(key, _)| *key == OsStr::new(name))
        .and_then(|(_, value)| value)
        .and_then(OsStr::to_str);
    value
        .unwrap_or_else(|| panic!("the lane sets {name}"))
        .to_owned()
}

fn entries(directory: &Path) -> Vec<OsString> {
    let listing =
        fs::read_dir(directory).unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    let names = listing.map(|entry| entry.expect("the directory lists").file_name());
    names.collect()
}

/// `measure` runs `bash <script> measure` over `lane.path("install")` into `lane.dir()`, in the
/// test process's environment with `env` laid over it, under [`LIMIT`].
fn measure(lane: &Lane, script: &Path, env: &[(&str, &str)]) -> Run {
    let install = lane.path("install");
    let mut command = Command::new("bash");
    command
        .arg(script)
        .arg("measure")
        .arg(install.join("lib"))
        .arg(install.join("include"))
        .arg(lane.dir())
        .envs(env.iter().copied());
    let output = bounded(command, LIMIT);
    Run {
        code: output.status.code(),
        stdout: text(output.stdout),
        stderr: text(output.stderr),
    }
}

fn native_install(lane: &Lane, archives: &[&str]) {
    let install = lane.path("install");
    let root = install.join("include");
    let lib = install.join("lib");
    made(&root.join("spdk"));
    made(&lib);
    written(
        &root.join("spdk/version.h"),
        "#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n#define SPDK_VERSION_PATCH 1\n",
    );
    written(
        &root.join("spdk/config.h"),
        "#define SPDK_CONFIG_ARCH stub\n#undef SPDK_CONFIG_ASAN\n",
    );
    written(
        &root.join("rte_build_config.h"),
        "#define RTE_MACHINE stub\n",
    );
    let source = install.join("x.c");
    let object = install.join("x.o");
    written(&source, "int x;\nint f(int *p) { return p[1]; }\n");
    let words = [OsStr::new("-c"), source.as_os_str(), OsStr::new("-o")];
    ran("cc", &[&words[..], &[object.as_os_str()]].concat());
    for name in archives {
        let archive = lib.join(name);
        let words = [OsStr::new("rcs"), archive.as_os_str(), object.as_os_str()];
        ran("ar", &words);
    }
    let stub = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "[ \"$PKG_CONFIG_LIBDIR\" = \"$SPDK_PKG_CONFIG_PATH\" ] || exit 1\n",
            "case \" $* \" in\n",
            "  *' --variable=includedir spdk_nvme '*) ;;\n",
            "  *' --variable=includedir libdpdk '*) echo {root} ;;\n",
            "  *' --variable=libdir '*) echo {lib} ;;\n",
            "  *' --cflags '*) echo '-I{root} -include rte_config.h -march=stub -mrtm ' ;;\n",
            "  *' --static --libs libdpdk '*) echo '-L{install}/lib -Wl,--whole-archive ",
            "-l:librte_eal.a -Wl,--no-whole-archive -lm' ;;\n",
            "  *) echo 25.03.0 ;;\nesac\n",
        ),
        root = root.display(),
        lib = lib.display(),
        install = install.display(),
    );
    executable(&lane.bin().join("pkg-config"), &stub);
}

/// `install_sh_crate` makes the scratch crate `lane.path("crate")`: a copy of the checkout's
/// install script at `native/install.sh`, a `native/header-digest.sh` that prints
/// [`HEADER_DIGEST`], and an empty `src/generated/installs/`.
fn install_sh_crate(lane: &Lane) -> PathBuf {
    let krate = lane.path("crate");
    made(&krate.join("native"));
    let copy = krate.join("native/install.sh");
    fs::copy(top().join(INSTALL), &copy)
        .unwrap_or_else(|error| panic!("{}: {error}", copy.display()));
    let digest = format!("#!/usr/bin/env bash\necho {HEADER_DIGEST}\n");
    executable(&krate.join("native/header-digest.sh"), &digest);
    made(&krate.join("src/generated/installs"));
    krate
}

/// `build_inputs` writes `<install>/share/spdk-sys/build-inputs.txt`: a line `configure <option>`
/// for each word of the `CONFIGURE` array of the checkout's install script, then a line
/// `make <variable>` for each of the two words of its `MAKE_VARIABLES` array.
fn build_inputs(install: &Path) {
    let script = read(&top().join(INSTALL));
    let configure = Regex::new(r"(?s)CONFIGURE=\((.*?)\)\n").expect("the pattern compiles");
    let configure = configure
        .captures(&script)
        .expect("the install script sets CONFIGURE");
    let variables = Regex::new(r#"MAKE_VARIABLES=\((\S+)\s+"(DPDK_DRIVERS=[^"]*)"\)"#)
        .expect("the pattern compiles");
    let variables = variables
        .captures(&script)
        .expect("the install script sets MAKE_VARIABLES");
    let mut lines: String = configure[1]
        .split_whitespace()
        .map(|option| format!("configure {option}\n"))
        .collect();
    for index in [1, 2] {
        lines.push_str(&format!("make {}\n", &variables[index]));
    }
    let share = install.join("share/spdk-sys");
    made(&share);
    written(&share.join("build-inputs.txt"), lines);
}

fn linked(original: &Path, link: &Path) {
    symlink(original, link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
}

fn removed(directory: &Path) {
    match fs::remove_dir_all(directory) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            panic!("{}: {error}", directory.display())
        }
        _ => {}
    }
}

/// `lineage_preflight` removes `root` and `evidence` of `lane`, makes the root again and runs
/// `bash scripts/rust-lane.sh preflight` there with `STUB_EXIT=0` under [`PREFLIGHT`]. The root
/// holds a copy of the checkout's lane script, links to the checkout's test inventory and install
/// script, the output `o`, one patch under `native/patches/` where `patch` holds, and one install
/// record `stub`: this machine's target line with [`FLAGS`], the `Header digest:` line,
/// `Output: o`, then `lineage`. The lane's `GITHUB_OUTPUT` names `github-output` in the scratch
/// directory. It returns the run, the record and the evidence directory.
fn lineage_preflight(lane: &Lane, lineage: &str, patch: bool) -> (Run, PathBuf, PathBuf) {
    let root = lane.path("root");
    let evidence = lane.path("evidence");
    removed(&root);
    removed(&evidence);
    let scripts = root.join("scripts");
    made(&scripts);
    let copy = scripts.join("rust-lane.sh");
    fs::copy(top().join(SCRIPT), &copy)
        .unwrap_or_else(|error| panic!("{}: {error}", copy.display()));
    let inventory = "scripts/test-inventory.json";
    linked(&top().join(inventory), &root.join(inventory));
    let native = root.join("crates/spdk-sys/native");
    made(&native);
    linked(&top().join(INSTALL), &native.join("install.sh"));
    if patch {
        made(&native.join("patches"));
        written(&native.join("patches/0001-fix.patch"), "--- a\n+++ b\n");
    }
    let generated = root.join("crates/spdk-sys/src/generated");
    made(&generated.join("outputs/o"));
    made(&generated.join("installs"));
    let record = generated.join("installs/stub");
    let target = format!("{}-unknown-linux-gnu", machine());
    let digest = "1".repeat(64);
    let head = format!("Target: {target}. {FLAGS}\nHeader digest: {digest}\nOutput: o\n");
    written(&record, format!("{head}{lineage}"));
    let mut command = lane.lane(&root, Path::new(SCRIPT), &["preflight"]);
    command
        .env("STUB_EXIT", "0")
        .env("GITHUB_OUTPUT", lane.path("github-output"));
    (lane.run_within(command, PREFLIGHT), record, evidence)
}

fn kept(path: &Path, step: &Run) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}\n{}", path.display(), step.stderr))
}

/// A record without a lineage gives `preflight` the lineage `unrecorded` in `native.txt` and in
/// the summary. A record whose lineage is the pinned `Source` line and what `measure` prints of
/// the install passes the lineage check, and `preflight` reports the record's SHA-256 as the
/// lineage. A lineage stale in an archive, a source commit, a compiler, a configuration or the
/// build inputs, and a root that holds a patch the measured lineage lacks, end `preflight` with
/// exit 1 and `records a lineage this install does not measure`.
#[test]
fn preflight_binds_the_record_lineage_and_refuses_one_the_install_does_not_measure() {
    let lane = Lane::new();
    native_install(&lane, &ARCHIVES);
    build_inputs(&lane.path("install"));
    let (step, _, evidence) = lineage_preflight(&lane, "", false);
    let native = kept(&evidence.join("native.txt"), &step);
    let unrecorded = "- install record lineage unrecorded";
    assert!(native.contains(unrecorded), "{native}{}", step.stderr);
    let summary = lane.read("summary.md");
    let line = "- install record crates/spdk-sys/src/generated/installs/stub lineage unrecorded";
    assert!(summary.contains(line), "{summary}");
    let measured = measure(&lane, &top().join(INSTALL), &[]);
    assert_eq!(measured.code, Some(0), "{}", measured.stderr);
    let measured = measured.stdout;
    let spdk = pin(&lane, "SPDK_COMMIT");
    let dpdk = pin(&lane, "DPDK_COMMIT");
    let lineage = format!("Source: SPDK {spdk} DPDK {dpdk}\n{measured}");
    let inputs = bytes(&lane.path("install/share/spdk-sys/build-inputs.txt"));
    let line = format!("Build inputs: {}\n", sha256(&inputs));
    assert!(measured.contains(&line), "{measured}");
    let (step, record, evidence) = lineage_preflight(&lane, &lineage, false);
    let failure = kept(&evidence.join("failure.txt"), &step);
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let digest = sha256(&bytes(&record));
    let native = kept(&evidence.join("native.txt"), &step);
    let line = format!("- install record lineage {digest}");
    assert!(native.contains(&line), "{native}");
    let archive = lineage
        .split("Archive: ")
        .nth(1)
        .expect("the lineage names an archive");
    let archive: String = archive.chars().take(8).collect();
    let rows = [
        (
            "an archive",
            lineage.replacen(&archive, "00000000", 1),
            false,
        ),
        (
            "a source commit",
            lineage.replace(&spdk, &"0".repeat(40)),
            false,
        ),
        (
            "a compiler",
            lineage.replace("Compilers: ", "Compilers: other;"),
            false,
        ),
        (
            "a configuration",
            lineage.replacen("Configure: ", "Configure: 0", 1),
            false,
        ),
        (
            "the build inputs",
            lineage.replacen("Build inputs: ", "Build inputs: 0", 1),
            false,
        ),
        ("the patch set", lineage.clone(), true),
    ];
    for (stale, text, patch) in rows {
        let (step, _, evidence) = lineage_preflight(&lane, &text, patch);
        assert_eq!(step.code, Some(1), "{stale}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step);
        let refused = "records a lineage this install does not measure";
        assert!(failure.contains(refused), "{stale}: {failure}");
    }
}

/// `bare` returns the path text unchanged. It panics if any byte falls outside the ASCII letters,
/// digits and `_@%+=:,./-`.
fn bare(path: &Path) -> String {
    let text = path.to_str().expect("the path is UTF-8");
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&byte);
    assert!(text.bytes().all(plain), "{text} needs quoting");
    text.to_owned()
}

const MAKE: &str = concat!(
    "#!/usr/bin/env bash\n",
    "[ \"$1\" != install ] || { mkdir -p \"$STUB_PREFIX\" && cp -a \"$STUB_INSTALL\"/. \"$STUB_PREFIX\"/; }\n",
);

const CONFIGURE: &str = concat!(
    "#!/bin/sh\nfor module in isa-l isa-l-crypto; do\n",
    "  [ -f \"$module/autogen.sh\" ] || { echo \"$module is required but was not found\" >&2; exit 1; }\n",
    "done\n",
);

/// `install.sh build` exits nonzero on a failed clone and 0 on a successful one, and both runs
/// leave `TMPDIR` empty. The recorded build's `build-inputs.txt` names its prefix and
/// `--target-arch=stub`, and the record holds the pinned commits and the digest of that file.
#[test]
fn the_controlled_build_records_its_install_and_leaves_no_tree() {
    let lane = Lane::new();
    native_install(&lane, &ARCHIVES);
    let install = lane.path("install");
    let staged = lane.path("staged");
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    let script = read(&top().join(INSTALL));
    let commit = |name: &str| {
        let pattern = Regex::new(&format!(r"(?m)^{name}=(\w+)$")).expect("the pattern compiles");
        let found = pattern.captures(&script);
        found.unwrap_or_else(|| panic!("the install script sets {name}"))[1].to_owned()
    };
    let (spdk, dpdk) = (commit("SPDK_COMMIT"), commit("DPDK_COMMIT"));
    let krate = install_sh_crate(&lane);
    let machine = machine();
    let record = krate.join(format!(
        "src/generated/installs/{machine}-unknown-linux-gnu-stub"
    ));
    let head = format!(
        "Target: {machine}-unknown-linux-gnu. {FLAGS}\nHeader digest: {HEADER_DIGEST}\nOutput: o\n"
    );
    written(&record, head);
    let configure = lane.path("configure");
    written(&configure, CONFIGURE);
    let git = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "[ \"$1\" != clone ] || {{ [ -z \"$STUB_CLONE_FAILS\" ] || exit 1; mkdir -p \"${{!#}}\"; ",
            "install -m 755 {configure} \"${{!#}}/configure\"; exit 0; }}\n",
            "[ \"$3\" != submodule ] || {{ tree=$2; shift 6; ",
            "[ $# -gt 0 ] || set -- dpdk isa-l isa-l-crypto; ",
            "for module; do mkdir -p \"$tree/$module\"; : > \"$tree/$module/autogen.sh\"; done; exit 0; }}\n",
            "[ \"$3\" != rev-parse ] || {{ case \"$2\" in */dpdk) echo {dpdk} ;; ",
            "*) echo {spdk} ;; esac; }}\n",
        ),
        configure = bare(&configure),
        dpdk = dpdk,
        spdk = spdk,
    );
    executable(&lane.bin().join("git"), &git);
    executable(&lane.bin().join("make"), MAKE);
    let scratch = lane.path("tmp");
    let build = |fails: bool| {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
            .arg("--target-arch=stub")
            .env("SPDK_PKG_CONFIG_PATH", install.join("lib/pkgconfig"))
            .env("TMPDIR", &scratch)
            .env("STUB_INSTALL", &staged)
            .env("STUB_PREFIX", &install);
        if fails {
            command.env("STUB_CLONE_FAILS", "1");
        }
        lane.run(command)
    };
    let step = build(true);
    assert_ne!(step.code, Some(0), "{}", step.stderr);
    let none: Vec<OsString> = Vec::new();
    assert_eq!(
        entries(&scratch),
        none,
        "TMPDIR holds the failed build's tree"
    );
    let step = build(false);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(
        entries(&scratch),
        none,
        "TMPDIR holds the recorded build's tree"
    );
    let inputs = read(&install.join("share/spdk-sys/build-inputs.txt"));
    let shown = install.display();
    let options = format!("configure --prefix={shown}\nconfigure --target-arch=stub\n");
    assert!(inputs.contains(&options), "{inputs}");
    let recorded = read(&record);
    let source = format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    assert!(recorded.contains(&source), "{recorded}");
    let digest = format!("Build inputs: {}\n", sha256(inputs.as_bytes()));
    assert!(recorded.contains(&digest), "{recorded}");
}

/// `install.sh record` exits 1 on an install without `build.txt`, on a `build.txt` whose
/// measurement differs from the install's, and on a record whose header digest differs from the
/// digest of the install's headers. On a digest mismatch, `install.sh record` reports both
/// digests and preserves the record's lineage. On a record whose target line and header digest
/// are the install's it exits 0 and writes the record's head, the `Source` line of `build.txt`
/// and the install's measurement in place of the old lineage. It exits 1 on a record whose target
/// line names another `-march` or a flag between the include root and `-include`.
#[test]
fn the_controlled_build_writes_the_lineage_and_only_from_its_own_record() {
    let lane = Lane::new();
    native_install(&lane, &ARCHIVES);
    let krate = install_sh_crate(&lane);
    let machine = machine();
    let record = krate.join(format!(
        "src/generated/installs/{machine}-unknown-linux-gnu-stub"
    ));
    let head = format!(
        "Target: {machine}-unknown-linux-gnu. {FLAGS}\nHeader digest: {HEADER_DIGEST}\nOutput: o\n"
    );
    let old = "Source: SPDK old DPDK old\n";
    let gone = format!("Archive: {}  libgone.a\n", "9".repeat(64));
    written(&record, format!("{head}{old}{gone}"));
    let install = lane.path("install");
    let script = krate.join("native/install.sh");
    let run = || {
        let mut command = lane.command("bash");
        command
            .arg(&script)
            .arg("record")
            .arg(&install)
            .env("SPDK_PKG_CONFIG_PATH", install.join("lib/pkgconfig"));
        lane.run(command)
    };
    let step = run();
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let refused = "only the controlled build writes a lineage";
    assert!(step.stderr.contains(refused), "{}", step.stderr);
    let share = install.join("share/spdk-sys");
    made(&share);
    build_inputs(&install);
    let measured = measure(&lane, &script, &[]);
    assert_eq!(measured.code, Some(0), "{}", measured.stderr);
    let measured = measured.stdout;
    let build = share.join("build.txt");
    let other = measured.replace("Compilers: ", "Compilers: x;");
    written(&build, format!("Source: SPDK a DPDK b\n{other}"));
    let step = run();
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let refused = "measures other than its controlled build";
    assert!(step.stderr.contains(refused), "{}", step.stderr);
    written(&build, format!("Source: SPDK a DPDK b\n{measured}"));
    let digest = "1".repeat(64);
    written(
        &record,
        format!("{}{old}", head.replace(HEADER_DIGEST, &digest)),
    );
    let step = run();
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let refused = format!(
        "records headers with digest {digest}, and this install's headers digest {HEADER_DIGEST}; \
         run regenerate.sh against this install, then install.sh record"
    );
    assert!(step.stderr.contains(&refused), "{}", step.stderr);
    let kept = read(&record);
    assert!(
        kept.contains(old),
        "the refused record lost its lineage: {kept}"
    );
    written(&record, format!("{head}{old}{gone}"));
    let step = run();
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let rewritten = read(&record);
    assert_eq!(
        rewritten,
        format!("{head}Source: SPDK a DPDK b\n{measured}")
    );
    let digest = sha256(&bytes(&install.join("lib/librte_eal.a")));
    let line = format!("Archive: {digest}  librte_eal.a\n");
    assert!(rewritten.contains(&line), "{rewritten}");
    let appended = rewritten.contains("libgone.a");
    assert!(!appended, "the record keeps the old lineage: {rewritten}");
    written(&record, head.replace("-march=stub", "-march=other"));
    let step = run();
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let refused = "-march=other -mrtm -Inative`, not this install's";
    assert!(step.stderr.contains(refused), "{}", step.stderr);
    let between = "-I/elsewhere/include -DNDEBUG -include";
    written(
        &record,
        head.replace("-I/elsewhere/include -include", between),
    );
    let step = run();
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let refused = "-DNDEBUG -include rte_config.h -march=stub -mrtm -Inative`, not this install's";
    assert!(step.stderr.contains(refused), "{}", step.stderr);
}

/// The ten archives hold distinct bytes, so a digest paired with the wrong name fails the case.
#[test]
fn measure_lists_every_archive_once_in_byte_order_with_its_digest() {
    let lane = Lane::new();
    let spdk = [
        "libspdk_nvme.a",
        "libspdk_ut_mock.a",
        "libspdk_util.a",
        "libspdk_Log.a",
        "libspdk_env_dpdk.a",
    ];
    let rte = ["librte_eal.a", "librte_ring.a", "librte_Bus_pci.a"];
    let isal = ["libisal.a", "libisal_crypto.a"];
    native_install(&lane, &[&spdk[..], &rte[..], &isal[..]].concat());
    let lib = lane.path("install/lib");
    let listed = || {
        let mut names: Vec<String> = entries(&lib)
            .into_iter()
            .map(|name| name.into_string().expect("the name is UTF-8"))
            .filter(|name| name.ends_with(".a") && !name.starts_with('.'))
            .collect();
        names.sort();
        names
    };
    let stamp = lane.path("stamp.c");
    let object = lane.path("stamp.o");
    for (index, name) in listed().iter().enumerate() {
        written(&stamp, format!("int stamp_{index};\n"));
        let words = [OsStr::new("-c"), stamp.as_os_str(), OsStr::new("-o")];
        ran("cc", &[&words[..], &[object.as_os_str()]].concat());
        let archive = lib.join(name);
        ran(
            "ar",
            &[OsStr::new("r"), archive.as_os_str(), object.as_os_str()],
        );
    }
    let script = top().join(INSTALL);
    let step = measure(&lane, &script, &[("LC_ALL", "en_US.UTF-8")]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let digest: BTreeMap<String, String> = listed()
        .into_iter()
        .map(|name| {
            let sum = sha256(&bytes(&lib.join(&name)));
            (name, sum)
        })
        .collect();
    let distinct: std::collections::BTreeSet<&String> = digest.values().collect();
    assert_eq!(distinct.len(), digest.len(), "two archives share bytes");
    let lines: Vec<&str> = step
        .stdout
        .lines()
        .filter(|line| line.starts_with("Archive: "))
        .collect();
    let expected: Vec<String> = digest
        .iter()
        .map(|(name, sum)| format!("Archive: {sum}  {name}"))
        .collect();
    assert_eq!(lines, expected);
    let ordered = |names: &[&'static str]| {
        let mut names = names.to_vec();
        names.sort_unstable();
        names
    };
    let groups = ordered(&spdk).into_iter().chain(ordered(&rte));
    let listing: String = groups
        .map(|name| format!("{}  {name}\n", digest[name]))
        .collect();
    assert_eq!(lane.read("native-archives.txt"), listing);
    let compilers = Regex::new(r"\nCompilers: (GCC|clang)[^\n]*\nConfigure: [0-9a-f]{64}\n")
        .expect("the pattern compiles");
    assert!(compilers.is_match(&step.stdout), "{}", step.stdout);
}

/// `measure` prints `Build inputs:` with the SHA-256 of the file's bytes where each configure
/// option and make variable stands on a line of its own, extra leading lines and a missing final
/// line feed included. It prints `stale` where the file lacks its first option, carries a
/// trailing space on it or ends its lines with CRLF, and `unrecorded` where the file is absent.
#[test]
fn measure_digests_build_inputs_naming_every_input_and_marks_others_stale() {
    let lane = Lane::new();
    native_install(&lane, &ARCHIVES);
    let install = lane.path("install");
    build_inputs(&install);
    let inputs = install.join("share/spdk-sys/build-inputs.txt");
    let whole = read(&inputs);
    let option = whole.lines().next().expect("build-inputs.txt holds a line");
    let first = format!("{option}\n");
    let rows = [
        (whole.clone(), None),
        (whole.trim_end_matches('\n').to_owned(), None),
        (format!("extra\n\n{whole}"), None),
        (whole.replace(&first, ""), Some("stale")),
        (
            whole.replace(&first, &format!("{option} \n")),
            Some("stale"),
        ),
        (whole.replace('\n', "\r\n"), Some("stale")),
    ];
    let script = top().join(INSTALL);
    for (text, expected) in rows {
        let shown: String = text.chars().take(40).collect();
        written(&inputs, &text);
        let step = measure(&lane, &script, &[]);
        assert_eq!(step.code, Some(0), "{shown:?}: {}", step.stderr);
        let value = expected.map_or_else(|| sha256(text.as_bytes()), str::to_owned);
        let line = format!("\nBuild inputs: {value}\n");
        assert!(step.stdout.contains(&line), "{shown:?}: {}", step.stdout);
    }
    fs::remove_file(&inputs).unwrap_or_else(|error| panic!("{}: {error}", inputs.display()));
    let step = measure(&lane, &script, &[]);
    let line = "\nBuild inputs: unrecorded\n";
    assert!(step.stdout.contains(line), "{}", step.stdout);
}
