//! Cases of the native install script `crates/spdk-sys/native/install.sh` and of the lineage check
//! of the lane's `preflight`. Each case builds a stand-in install under a [`Lane`]'s scratch
//! directory. A start of the install script's `measure` takes the test process's own environment
//! through [`bounded`], and so do `cc`, `ar` and `uname`, except that `measure`, `cc` and `ar` get
//! `TMPDIR` naming the lane's `tmp`; every other start of the install script
//! or of the lane script takes the lane's environment through [`Lane::run`] or
//! [`Lane::run_within`]. The cases need `cc`, `ar`, `readelf`, `nproc` and `find` on `PATH`, and each
//! record's target line names the machine `uname -m` prints. The three patch cases are the apply
//! case, the listing case and the renamed-checkout case. They also need `git`, `cp` and `install`
//! on `PATH`, and the last of them `mv`: each starts the host's `git` on a scratch repository.
//! The lineage case also needs the
//! pinned toolchain, with which the checkout's launcher builds the tool `lane-read` that the
//! lane's `preflight` starts, and so do the build case and the patch cases, whose
//! `install.sh build` starts the tool `native-install` through that launcher. In the lineage,
//! build, patch and record cases
//! [`stand_in_pkg_config`] panics unless the install path is a shell word of ASCII letters, ASCII
//! digits and `_@%+=:,./-`, because the stand-in `pkg-config` prints that path bare and both
//! scripts split its flags on whitespace. The patch cases also panic unless the lane's path, as
//! spelled and as resolved, holds only the bytes of [`LISTED`]: the build refuses another prefix
//! ahead of its apply, and no patch case passes with no patch applied. The case of `record`'s
//! scratch steps puts a stand-in `mktemp` ahead of the one on `PATH`, and the case of the default
//! ACL starts `setfacl`.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::native_install::cleared::KEPT;
use kestrike_tools::tools::native_install::prefix::LISTED;
use regex::Regex;

use crate::fis_support::absent;
use crate::pre_push_checks::push::{Run, directory, top};
use crate::restart::{bounded, executable, shell_word};
use crate::rust_lane::{LIMIT, Lane, own_path};
use crate::scratch_support::executable_on;

/// The digest the scratch crate's `native/header-digest.sh` prints for every install.
const HEADER_DIGEST: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// The limit of a lane run. [`LIMIT`] bounds each start of the install script, `cc`, `ar` and
/// `uname`.
const PREFLIGHT: Duration = Duration::from_secs(120);

const INSTALL: &str = "crates/spdk-sys/native/install.sh";
const PATCHES: &str = "crates/spdk-sys/native/patches";
const SCRIPT: &str = "scripts/rust-lane.sh";
const ARCHIVES: [&str; 2] = ["libspdk_nvme.a", "librte_eal.a"];

/// The flags [`record_head`] writes behind `Target: <machine>-unknown-linux-gnu. `.
const FLAGS: &str = "Flags: -I/elsewhere/include -include rte_config.h -march=stub -mrtm -Inative";

fn text(bytes: Vec<u8>, what: &str) -> String {
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{what} prints UTF-8: {error}"))
}

fn made(path: &Path) {
    directory(path, 0o700);
    assert!(path.is_dir(), "{} is no directory", path.display());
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

fn copied(from: &Path, to: &Path) {
    fs::copy(from, to).unwrap_or_else(|error| panic!("{}: {error}", to.display()));
}

/// `ran` runs `program` with `args` in the test process's environment under [`LIMIT`] and panics
/// unless it exits 0. Where `tmp` is `Some`, `TMPDIR` names it. `ran` returns the bytes of the
/// standard output.
fn ran(program: &str, args: &[&OsStr], tmp: Option<&Path>) -> Vec<u8> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(tmp) = tmp {
        command.env("TMPDIR", tmp);
    }
    let output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{program} {args:?}: {}: {stderr}",
        output.status
    );
    output.stdout
}

fn compiled(lane: &Lane, source: &Path, object: &Path) {
    let words = [
        OsStr::new("-c"),
        source.as_os_str(),
        OsStr::new("-o"),
        object.as_os_str(),
    ];
    ran("cc", &words, Some(&lane.path("tmp")));
}

fn machine() -> String {
    let output = ran("uname", &[OsStr::new("-m")], None);
    text(output, "uname").trim_end().to_owned()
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

fn record_head(machine: &str, digest: &str) -> String {
    format!("Target: {machine}-unknown-linux-gnu. {FLAGS}\nHeader digest: {digest}\nOutput: o\n")
}

fn stub_record(krate: &Path, machine: &str) -> PathBuf {
    krate.join(format!(
        "src/generated/installs/{machine}-unknown-linux-gnu-stub"
    ))
}

/// `measured` runs `bash <script> measure` over `lane.path("install")` into `lane.dir()`, in the
/// test process's environment without `BASH_ENV`, with `env` and `TMPDIR` naming
/// `lane.path("tmp")` laid over it, under [`LIMIT`].
fn measured(lane: &Lane, script: &Path, env: &[(&str, &str)]) -> Run {
    let install = lane.path("install");
    let mut command = Command::new("bash");
    command
        .arg(script)
        .arg("measure")
        .arg(install.join("lib"))
        .arg(install.join("include"))
        .arg(lane.dir())
        .env_remove("BASH_ENV")
        .envs(env.iter().copied())
        .env("TMPDIR", lane.path("tmp"));
    let output = bounded(command, LIMIT);
    Run {
        code: output.status.code(),
        stdout: text(output.stdout, "measure"),
        stderr: text(output.stderr, "measure"),
    }
}

/// `lineage_of` runs [`measured`] in the test process's environment with `TMPDIR` naming
/// `lane.path("tmp")`, panics unless `measure` exits 0, and returns its standard output.
fn lineage_of(lane: &Lane, script: &Path) -> String {
    let step = measured(lane, script, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    step.stdout
}

fn stand_in_install(lane: &Lane, archives: &[&str]) {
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
    compiled(lane, &source, &object);
    for name in archives {
        let archive = lib.join(name);
        let words = [OsStr::new("rcs"), archive.as_os_str(), object.as_os_str()];
        ran("ar", &words, Some(&lane.path("tmp")));
    }
}

/// `stand_in_pkg_config` writes `pkg-config` into the lane's `bin/`, answering for the install at
/// `lane.path("install")` where `PKG_CONFIG_LIBDIR` equals `SPDK_PKG_CONFIG_PATH` and exiting 1
/// elsewhere. It panics unless that path is a shell word that needs no quoting, since the stand-in
/// prints it bare.
fn stand_in_pkg_config(lane: &Lane) {
    let install = lane.path("install");
    let shown = install.display().to_string();
    assert_eq!(
        shell_word(&install),
        shown,
        "the stand-in pkg-config prints this install path unquoted, and both scripts split its flags on whitespace"
    );
    let root = install.join("include");
    let lib = install.join("lib");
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

fn scratch_crate(lane: &Lane) -> PathBuf {
    scratch_crate_under(lane.dir())
}

/// `scratch_crate_under` makes under `root` what the install script reads of a checkout: a copy
/// of the script, a link to the checkout's launcher, a `native/header-digest.sh` that prints
/// [`HEADER_DIGEST`], an empty `native/patches` and an empty directory of install records. It
/// returns the crate's directory, `crates/spdk-sys` under `root`.
fn scratch_crate_under(root: &Path) -> PathBuf {
    let krate = root.join("crates/spdk-sys");
    made(&krate.join("native/patches"));
    copied(&top().join(INSTALL), &krate.join("native/install.sh"));
    made(&root.join("scripts"));
    linked(
        &top().join("scripts/tool.sh"),
        &root.join("scripts/tool.sh"),
    );
    let digest = format!("#!/usr/bin/env bash\necho {HEADER_DIGEST}\n");
    executable(&krate.join("native/header-digest.sh"), &digest);
    made(&krate.join("src/generated/installs"));
    krate
}

/// `recorded_inputs` writes `<install>/share/spdk-sys/build-inputs.txt`: a line
/// `configure <option>` for each word of the `CONFIGURE` array of the checkout's install script,
/// then a line `make <variable>` for each of the two words of its `MAKE_VARIABLES` array.
fn recorded_inputs(install: &Path) {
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

/// The one patch a build case writes under `native/patches/` as `0001-fix.patch`.
const PATCH: &str = "--- a\n+++ b\n";

/// The two patches `preflight_in` writes under `native/patches/` for the patch-set row, as name
/// and text, in the name order of the C locale.
const PATCH_SET: [(&str, &str); 2] = [
    ("0001-fix.patch", PATCH),
    ("0002-fix.patch", "--- c\n+++ d\n"),
];

/// `preflight_in` removes `root` and `evidence` of `lane`, makes the root again and runs
/// `bash scripts/rust-lane.sh preflight` there with `STUB_EXIT=0` under [`PREFLIGHT`]. The root
/// holds a copy of the checkout's lane script, links to the checkout's test inventory and install
/// script, the output `o`, `native/patches/`, and one install record `stub`: the target line of
/// `machine` with [`FLAGS`], the `Header digest:` line, `Output: o`, then `lineage`. Where
/// `patches` is `Some`, `native/patches/` holds each of its files by name and text, as
/// `0001-fix.patch` and `0002-fix.patch` of [`PATCH_SET`]; otherwise it is a link to the
/// checkout's. The lane's `GITHUB_OUTPUT` names `github-output` in the scratch
/// directory. Under `STUB_EXIT=0` the stand-in Cargo lists no registry test, so a run whose lineage
/// check passes exits 1 and writes `failure.txt`. `preflight_in` returns the run, the record and
/// the evidence directory.
fn preflight_in(
    lane: &Lane,
    machine: &str,
    lineage: &str,
    patches: Option<&[(&str, &str)]>,
) -> (Run, PathBuf, PathBuf) {
    let root = lane.path("root");
    let evidence = lane.path("evidence");
    removed(&root);
    removed(&evidence);
    let scripts = root.join("scripts");
    made(&scripts);
    copied(&top().join(SCRIPT), &scripts.join("rust-lane.sh"));
    for shared in ["scripts/test-inventory.json", "scripts/tool.sh"] {
        linked(&top().join(shared), &root.join(shared));
    }
    let native = root.join("crates/spdk-sys/native");
    made(&native);
    linked(&top().join(INSTALL), &native.join("install.sh"));
    if let Some(patches) = patches {
        made(&native.join("patches"));
        for (name, text) in patches {
            written(&native.join("patches").join(name), text);
        }
    } else {
        linked(&top().join(PATCHES), &native.join("patches"));
    }
    let generated = root.join("crates/spdk-sys/src/generated");
    made(&generated.join("outputs/o"));
    made(&generated.join("installs"));
    let record = generated.join("installs/stub");
    let head = record_head(machine, &"1".repeat(64));
    written(&record, format!("{head}{lineage}"));
    let mut command = lane.lane(&root, Path::new(SCRIPT), &["preflight"]);
    command
        .env("STUB_EXIT", "0")
        .env("GITHUB_OUTPUT", lane.path("github-output"));
    (lane.run_within(command, PREFLIGHT), record, evidence)
}

#[track_caller]
fn kept(path: &Path, step: &Run, run: &str) -> String {
    match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => panic!("{run}: {}: {error}\n{}", path.display(), step.stderr),
    }
}

#[track_caller]
fn refused(step: &Run, reason: &str) {
    assert_eq!(step.code, Some(1), "{reason}: {}", step.stderr);
    assert!(step.stderr.contains(reason), "{reason}: {}", step.stderr);
}

/// A record without a lineage gives `preflight` the lineage `unrecorded` in `native.txt` and in
/// the summary. A record whose lineage is the pinned `Source` line and what `measure` prints of
/// the install passes the lineage check, and `preflight` reports the record's SHA-256 as the
/// lineage. A lineage stale in an archive, a source commit, a compiler, a configuration or the
/// build inputs, and a root that holds a patch the measured lineage lacks, end `preflight` with
/// exit 1 and `records a lineage this install does not measure`; on the patch-set row the measured
/// `Patches` line is the SHA-256 of the two `sha256sum` lines of `0001-fix.patch` and
/// `0002-fix.patch`, in that order, so a digest of the first file alone differs from it.
#[test]
fn preflight_binds_the_record_lineage_and_refuses_one_the_install_does_not_measure() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    recorded_inputs(&lane.path("install"));
    let machine = machine();
    let (step, _, evidence) = preflight_in(&lane, &machine, "", None);
    let native = kept(&evidence.join("native.txt"), &step, "unrecorded");
    let unrecorded = "- install record lineage unrecorded";
    assert!(native.contains(unrecorded), "{native}{}", step.stderr);
    let summary = lane.read("summary.md");
    let line = "- install record crates/spdk-sys/src/generated/installs/stub lineage unrecorded";
    assert!(summary.contains(line), "{summary}");
    let measure = lineage_of(&lane, &top().join(INSTALL));
    let spdk = pin(&lane, "SPDK_COMMIT");
    let dpdk = pin(&lane, "DPDK_COMMIT");
    let lineage = format!("Source: SPDK {spdk} DPDK {dpdk}\n{measure}");
    let inputs = bytes(&lane.path("install/share/spdk-sys/build-inputs.txt"));
    let line = format!("Build inputs: {}\n", hexdigest(&inputs));
    assert!(measure.contains(&line), "{measure}");
    let (step, record, evidence) = preflight_in(&lane, &machine, &lineage, None);
    let failure = kept(&evidence.join("failure.txt"), &step, "matching");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let digest = hexdigest(&bytes(&record));
    let native = kept(&evidence.join("native.txt"), &step, "matching");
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
            None,
        ),
        (
            "a source commit",
            lineage.replace(&spdk, &"0".repeat(40)),
            None,
        ),
        (
            "a compiler",
            lineage.replace("Compilers: ", "Compilers: other;"),
            None,
        ),
        (
            "a configuration",
            lineage.replacen("Configure: ", "Configure: 0", 1),
            None,
        ),
        (
            "the build inputs",
            lineage.replacen("Build inputs: ", "Build inputs: 0", 1),
            None,
        ),
        ("the patch set", lineage.clone(), Some(&PATCH_SET[..])),
    ];
    let listing: String = PATCH_SET
        .iter()
        .map(|(name, text)| format!("{}  patches/{name}\n", hexdigest(text.as_bytes())))
        .collect();
    let patches = format!("Patches: {}", hexdigest(listing.as_bytes()));
    for (stale, text, patch) in rows {
        let (step, _, evidence) = preflight_in(&lane, &machine, &text, patch);
        assert_eq!(step.code, Some(1), "{stale}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step, stale);
        let refusal = "records a lineage this install does not measure";
        assert!(failure.contains(refusal), "{stale}: {failure}");
        if patch.is_some() {
            let measured = kept(&evidence.join("native-lineage.txt"), &step, stale);
            let line = measured.lines().find(|line| line.starts_with("Patches: "));
            assert_eq!(line, Some(patches.as_str()), "{stale}: {measured}");
        }
    }
}

/// `build` starts `configure` and `make` under a cleared environment, so the stand-in
/// `make install` finds the lane's `staged` directory beside its own and copies it under the
/// `DESTDIR` of its command line, at the prefix `configure` kept. Any other `make` call exits 0.
const MAKE: &str = concat!(
    "#!/usr/bin/env bash\n",
    "[ \"$1\" = install ] || exit 0\n",
    "into=${2#DESTDIR=}$(cat configured)\n",
    "mkdir -p \"$into\" && cp -a \"$(dirname \"$0\")/../staged\"/. \"$into\"/\n",
);

/// The stand-in `configure` exits 1 unless its tree holds `isa-l/autogen.sh` and
/// `isa-l-crypto/autogen.sh`, and keeps its `--prefix`, as SPDK's keeps it for the install.
const CONFIGURE: &str = concat!(
    "#!/bin/sh\nfor module in isa-l isa-l-crypto; do\n",
    "  [ -f \"$module/autogen.sh\" ] || { echo \"$module is required but was not found\" >&2; exit 1; }\n",
    "done\n",
    "for word; do case $word in --prefix=*) echo \"${word#--prefix=}\" > configured ;; esac; done\n",
);

/// `script_pin` returns the commit the install script assigns to `name`.
fn script_pin(name: &str) -> String {
    let script = read(&top().join(INSTALL));
    let pattern = Regex::new(&format!(r"(?m)^{name}=(\w+)$")).expect("the pattern compiles");
    let found = pattern.captures(&script);
    found.unwrap_or_else(|| panic!("the install script sets {name}"))[1].to_owned()
}

/// `build_stand_ins` writes the stand-ins of `git` and `make` into the lane's `bin/` and returns
/// the SPDK and DPDK commits the install script pins, which the `git` stand-in prints. Its clone
/// installs `configure` into the tree.
fn build_stand_ins(lane: &Lane, configure: &str, make: &str) -> (String, String) {
    let (spdk, dpdk) = (script_pin("SPDK_COMMIT"), script_pin("DPDK_COMMIT"));
    let file = lane.path("configure");
    written(&file, configure);
    // On `submodule update` with no module named the stand-in writes all three markers, so a build
    // that names its modules and leaves out `isa-l` or `isa-l-crypto` fails at `configure`.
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
        configure = shell_word(&file),
        dpdk = dpdk,
        spdk = spdk,
    );
    executable(&lane.bin().join("git"), &git);
    executable(&lane.bin().join("make"), make);
    (spdk, dpdk)
}

/// The variables a Bash script sets for itself under an empty environment.
const SHELL_SET: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];

/// The tool refuses a PREFIX that holds a byte outside [`LISTED`], as spelled or as resolved.
fn in_list(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    bytes.iter().all(|byte| LISTED.as_bytes().contains(byte))
}

/// `plain` is the install script's test of a PREFIX it configures as spelled: no component of
/// `path` is empty, `.` or `..`.
fn plain(path: &Path) -> bool {
    let spelled = format!("{}/", path.display());
    !["//", "/./", "/../"]
        .iter()
        .any(|form| spelled.contains(form))
}

/// `install.sh build` exits nonzero on a failed clone and 0 on a successful one, and both runs
/// leave `TMPDIR` empty. The recorded build's `build-inputs.txt` names its prefix and
/// `--target-arch=stub`, and the record holds the pinned commits and the digest of that file.
/// After each of the two runs a control run with the same inputs and a `BASH_ENV` that defines
/// `trap` as a no-op function leaves at least one tree in `TMPDIR`, so each emptiness assertion
/// has a run where it fails.
#[test]
fn the_controlled_build_records_its_install_and_leaves_no_tree() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let install = lane.path("install");
    let staged = lane.path("staged");
    // `install.sh build` takes a prefix that is absent or empty; the stand-in `make install` copies
    // the staged files into it.
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    // The staged install holds a link at each of the two names `build` writes, so a write
    // through either name lands in a file outside the install.
    let outside = lane.path("outside-build.txt");
    let outside_inputs = lane.path("outside-build-inputs.txt");
    made(&staged.join("share/spdk-sys"));
    for (file, name) in [
        (&outside, "build.txt"),
        (&outside_inputs, "build-inputs.txt"),
    ] {
        written(file, "kept\n");
        linked(file, &staged.join("share/spdk-sys").join(name));
    }
    let (spdk, dpdk) = build_stand_ins(&lane, CONFIGURE, MAKE);
    let krate = scratch_crate(&lane);
    // `build` measures from the directory it installs into, and the patch set stands in the crate.
    made(&krate.join("native/patches"));
    written(&krate.join("native/patches/0001-fix.patch"), PATCH);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    written(&record, record_head(&machine, HEADER_DIGEST));
    let hook = lane.path("no-trap.sh");
    written(&hook, "trap() { :; }\n");
    let scratch = lane.path("build-tmp");
    made(&scratch);
    let resolved = fs::canonicalize(lane.dir())
        .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
        .join("install");
    // The build configures and records under PREFIX as spelled where its components are plain.
    let used = if plain(&install) {
        install.clone()
    } else {
        resolved.clone()
    };
    let build = |env: &[(&str, &OsStr)]| {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
            .arg("--target-arch=stub")
            .env("SPDK_PKG_CONFIG_PATH", used.join("lib/pkgconfig"))
            .env("TMPDIR", &scratch)
            .envs(env.iter().copied());
        lane.run(command)
    };
    let fails = ("STUB_CLONE_FAILS", OsStr::new("1"));
    let untrapped = ("BASH_ENV", hook.as_os_str());
    let none: Vec<OsString> = Vec::new();
    if !in_list(&install) || !in_list(&resolved) {
        let step = build(&[]);
        assert_eq!(step.code, Some(1), "{}", step.stderr);
        assert!(
            step.stderr.contains(" holds the byte `"),
            "the lane's directory {} holds a byte outside the tool's list, so the build is \
             refused for that byte: {}",
            resolved.display(),
            step.stderr
        );
        assert_eq!(
            entries(&scratch),
            none,
            "TMPDIR holds the refused build's tree"
        );
        return;
    }
    let step = build(&[fails]);
    assert_ne!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(
        entries(&scratch),
        none,
        "TMPDIR holds the failed build's tree"
    );
    let step = build(&[fails, untrapped]);
    assert_ne!(step.code, Some(0), "{}", step.stderr);
    assert_ne!(
        entries(&scratch),
        none,
        "the untrapped failed build left no tree in TMPDIR"
    );
    removed(&scratch);
    made(&scratch);
    let step = build(&[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(
        entries(&scratch),
        none,
        "TMPDIR holds the recorded build's tree"
    );
    let inputs = read(&install.join("share/spdk-sys/build-inputs.txt"));
    let shown = used.display();
    let options = format!("configure --prefix={shown}\nconfigure --target-arch=stub\n");
    assert!(inputs.contains(&options), "{inputs}");
    let named = format!(
        "prefix {} resolves to {}\n",
        install.display(),
        resolved.display()
    );
    assert_eq!(
        inputs.ends_with(&named),
        install.as_os_str() != resolved.as_os_str(),
        "{inputs}"
    );
    let recorded = read(&record);
    let source = format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    assert!(recorded.contains(&source), "{recorded}");
    let digest = format!("Build inputs: {}\n", hexdigest(inputs.as_bytes()));
    assert!(recorded.contains(&digest), "{recorded}");
    let listing = format!("{}  patches/0001-fix.patch\n", hexdigest(PATCH.as_bytes()));
    let patches = format!("Patches: {}\n", hexdigest(listing.as_bytes()));
    assert!(recorded.contains(&patches), "{recorded}");
    let built = read(&install.join("share/spdk-sys/build.txt"));
    assert!(built.contains(&patches), "{built}");
    for (file, name) in [
        (&outside, "build.txt"),
        (&outside_inputs, "build-inputs.txt"),
    ] {
        assert_eq!(
            read(file),
            "kept\n",
            "the build wrote {name} through a staged link"
        );
        let entry = install.join("share/spdk-sys").join(name);
        let found = fs::symlink_metadata(&entry).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(found.is_file(), "the build left the staged link at {name}");
    }
    removed(&install);
    written(&record, record_head(&machine, HEADER_DIGEST));
    let step = build(&[untrapped]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_ne!(
        entries(&scratch),
        none,
        "the untrapped recorded build left no tree in TMPDIR"
    );
}

/// A patch that changes the one line of `file` from `old` to `new`. `file` is the path from the
/// root of the tree the patch applies to.
fn one_line_patch(file: &str, old: &str, new: &str) -> String {
    format!("--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-{old}\n+{new}\n")
}

/// `patch_set` writes each of `patches`, as name and text, under `native/patches/` of `krate`. It
/// writes the second first and the first last, so neither the order of creation nor its reverse
/// is the order of the names where `patches` holds three or more.
fn patch_set(krate: &Path, patches: &[(&str, String)]) {
    let directory = krate.join("native/patches");
    made(&directory);
    for (name, text) in patches.iter().cycle().skip(1).take(patches.len()) {
        written(&directory.join(name), text);
    }
}

/// `host_git` runs the host's `git` in `tree` with `words` in the lane's environment, which holds
/// no Git variable of the test process and an empty configuration, and returns the run.
fn host_git(lane: &Lane, git: &Path, tree: &Path, words: &[&OsStr]) -> Run {
    let mut command = lane.command(git);
    let identity = ["user.name=case", "user.email=case@example.invalid"];
    command.arg("-C").arg(tree);
    for setting in identity.into_iter().chain(["advice.addEmbeddedRepo=false"]) {
        command.arg("-c").arg(setting);
    }
    command.args(words);
    lane.run(command)
}

/// `apply_fixture` makes `template` a Git repository that tracks `top.c` and holds the
/// repository `dpdk`, which tracks `dpdk/sub.c`, as a gitlink of its index: the shape of the
/// pinned SPDK tree with its `dpdk` submodule checked out. Each file holds the one line `one`.
///
/// # Panics
///
/// `apply_fixture` panics where a Git command fails, and where the index of `template` holds
/// `dpdk` as anything but a gitlink.
fn apply_fixture(lane: &Lane, git: &Path, template: &Path) {
    let sub = template.join("dpdk");
    made(&sub);
    written(&template.join("top.c"), "one\n");
    written(&sub.join("sub.c"), "one\n");
    let trees: [(&Path, &[&str]); 2] = [(&sub, &["sub.c"]), (template, &["top.c", "dpdk"])];
    for (tree, tracked) in trees {
        let added: Vec<&str> = ["add"].into_iter().chain(tracked.iter().copied()).collect();
        let steps: [&[&str]; 3] = [
            &["init", "--quiet"],
            &added,
            &["commit", "--quiet", "-m", "fixture"],
        ];
        for words in steps {
            let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
            let step = host_git(lane, git, tree, &words);
            let shown = tree.display();
            assert_eq!(
                step.code,
                Some(0),
                "git {words:?} in {shown}: {}",
                step.stderr
            );
        }
    }
    let words = ["ls-files", "--stage", "dpdk"].map(OsStr::new);
    let entry = host_git(lane, git, template, &words);
    assert!(
        entry.stdout.starts_with("160000 "),
        "the index of the fixture's tree holds dpdk as a gitlink: {}{}",
        entry.stdout,
        entry.stderr
    );
}

/// The stand-in `configure` of the patch cases. `build` starts it under a cleared environment, so
/// its text holds the path of `seen`. As it starts it writes to `seen` the line of
/// `top.c` and of `dpdk/sub.c` and, for the tree's repository and for `dpdk`, whether the index
/// still holds what the clone checked out. It keeps its `--prefix`, as [`CONFIGURE`] does for the
/// stand-in `make install`. `git` is the host's.
fn seeing_configure(git: &Path, seen: &Path) -> String {
    format!(
        concat!(
            "#!/usr/bin/env bash\n{{\n",
            "  printf 'top.c: %s\\n' \"$(cat top.c)\"\n",
            "  printf 'dpdk/sub.c: %s\\n' \"$(cat dpdk/sub.c)\"\n",
            "  for tree in . dpdk; do\n",
            "    if {git} -C \"$tree\" diff --cached --quiet; then state='as cloned'; ",
            "else state=changed; fi\n",
            "    echo \"index of $tree: $state\"\n",
            "  done\n",
            "}} > {seen}\n",
            "for word; do case $word in --prefix=*) echo \"${{word#--prefix=}}\" > configured ;; ",
            "esac; done\n",
        ),
        git = shell_word(git),
        seen = shell_word(seen),
    )
}

/// What [`seeing_configure`] writes where the three patches of the apply case were applied in
/// name order to the tree's files alone.
const SEEN: &str =
    "top.c: three\ndpdk/sub.c: two\nindex of .: as cloned\nindex of dpdk: as cloned\n";

/// What the patch cases share: a stand-in install staged for the stand-in `make install`, the
/// stand-in `pkg-config`, [`apply_fixture`]'s tree, and stand-ins of `git`, `configure` and `make`
/// in the lane's `bin/`. The stand-in `git` answers `clone` with a copy of the tree whose two
/// indexes it refreshes, so each index reads its copied files as unchanged. It runs `apply` with
/// the host's `git`, answers the two `rev-parse` calls with the script's pins and leaves the
/// copy as it is on `checkout` and `submodule update`. `configure` is [`seeing_configure`], which
/// writes what it finds to `seen`.
struct Patched<'lane> {
    lane: &'lane Lane,
    git: PathBuf,
    template: PathBuf,
    install: PathBuf,
    staged: PathBuf,
    resolved: PathBuf,
    scratch: PathBuf,
    seen: PathBuf,
}

impl<'lane> Patched<'lane> {
    /// `new` makes the stand-ins. The stand-in `git` runs `cloned`, one command list of shell,
    /// behind the copy that answers `clone`.
    ///
    /// # Panics
    ///
    /// `new` panics where a stand-in cannot be made, and where the lane's path, as spelled or as
    /// resolved, holds a byte outside [`LISTED`]: the build refuses such a prefix ahead of its
    /// clone, so a case under it would end with no patch applied.
    fn new(lane: &'lane Lane, cloned: &str) -> Self {
        stand_in_install(lane, &ARCHIVES);
        stand_in_pkg_config(lane);
        let install = lane.path("install");
        let staged = lane.path("staged");
        fs::rename(&install, &staged)
            .unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
        let resolved = fs::canonicalize(lane.dir())
            .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
            .join("install");
        assert!(
            in_list(&install) && in_list(&resolved),
            "the patch cases need a lane whose path, as spelled and as resolved, holds only the \
             bytes `{LISTED}`, since the build refuses another prefix ahead of its apply: {}",
            resolved.display()
        );
        let git = executable_on("git", &own_path());
        let template = lane.path("template");
        apply_fixture(lane, &git, &template);
        let seen = lane.path("seen");
        let configure = lane.path("configure");
        written(&configure, seeing_configure(&git, &seen));
        let stand_in = format!(
            concat!(
                "#!/usr/bin/env bash\n",
                "[ \"$1\" != clone ] || {{ cp -a {template} \"${{!#}}\" ",
                "&& {git} -C \"${{!#}}\" update-index -q --refresh ",
                "&& {git} -C \"${{!#}}/dpdk\" update-index -q --refresh ",
                "&& install -m 755 {configure} \"${{!#}}/configure\" && {{ {cloned}; }}; exit; }}\n",
                "[ \"$3\" != apply ] || exec {git} \"$@\"\n",
                "[ \"$3\" != rev-parse ] || {{ case \"$2\" in */dpdk) echo {dpdk} ;; ",
                "*) echo {spdk} ;; esac; }}\n",
            ),
            template = shell_word(&template),
            configure = shell_word(&configure),
            git = shell_word(&git),
            cloned = cloned,
            dpdk = script_pin("DPDK_COMMIT"),
            spdk = script_pin("SPDK_COMMIT"),
        );
        executable(&lane.bin().join("git"), &stand_in);
        executable(&lane.bin().join("make"), MAKE);
        let scratch = lane.path("build-tmp");
        made(&scratch);
        Self {
            lane,
            git,
            template,
            install,
            staged,
            resolved,
            scratch,
            seen,
        }
    }

    /// `build` runs `install.sh build` by its relative path from `root`, the top of a checkout,
    /// into the lane's `install`, with `env` laid over the lane's environment. The stand-in
    /// `pkg-config` answers for the prefix the script configures: the lane's `install` as spelled
    /// where each of its components is a plain name, and its resolved path otherwise.
    fn build(&self, root: &Path, env: &[(&str, &OsStr)]) -> Run {
        let used = if plain(&self.install) {
            &self.install
        } else {
            &self.resolved
        };
        let mut command = self.lane.command("bash");
        command
            .current_dir(root)
            .arg(INSTALL)
            .arg("build")
            .arg(&self.install)
            .arg("--target-arch=stub")
            .env("SPDK_PKG_CONFIG_PATH", used.join("lib/pkgconfig"))
            .env("TMPDIR", &self.scratch)
            .envs(env.iter().copied());
        self.lane.run(command)
    }

    /// `measure` runs `install.sh measure` by its relative path from `root` over the staged
    /// install into the lane's `measured`, with `env` laid over the lane's environment.
    fn measure(&self, root: &Path, env: &[(&str, &OsStr)]) -> Run {
        let measured = self.lane.path("measured");
        made(&measured);
        let mut command = self.lane.command("bash");
        command
            .current_dir(root)
            .arg(INSTALL)
            .arg("measure")
            .args([
                self.staged.join("lib"),
                self.staged.join("include"),
                measured,
            ])
            .envs(env.iter().copied());
        self.lane.run(command)
    }
}

/// The `Patches` line `measure` prints for `patches`, as name and text in the order of the
/// names: the SHA-256 of their `sha256sum` lines.
fn patches_line(patches: &[(&str, String)]) -> String {
    let listing: String = patches
        .iter()
        .map(|(name, text)| format!("{}  patches/{name}\n", hexdigest(text.as_bytes())))
        .collect();
    format!("Patches: {}\n", hexdigest(listing.as_bytes()))
}

/// `install.sh build`, started by its relative path under a `CDPATH` that names a second checkout,
/// that checkout's crate and the directory a command stands in, applies the patches of the
/// checkout it was started in. The host's
/// `git apply` runs on a copy of [`apply_fixture`]'s tree: `0001-top.patch` and
/// `0003 top again.patch` change a file the tree's repository tracks, the second only behind the
/// first, and `0002-sub.patch` changes a file of the `dpdk` submodule. `configure` starts behind
/// the three and finds both files changed and both indexes as cloned, and the build's record
/// holds the `Patches` digest of those three files while the second checkout's record keeps its
/// bytes. Under `CDPATH=.` the script's `measure`, started the same way, prints the `Patches`
/// line of those three files as its first line, so no `cd` of the script printed the directory
/// it entered. Both runs read a `BASH_ENV` file that sets, in the script's shell alone, a
/// `GLOBIGNORE` hiding every path under a `patches` directory and every name that ends in `.a`
/// from pathname expansion and
/// `GLOBSORT=-name`, which Bash 5.3 and later read as the descending order of names: the set
/// and its order are those of the names all the same, and [`patch_set`] wrote the files in
/// another order. `git apply --index` at the tree's root refuses `0002-sub.patch`, so a build that
/// applies with `--index` fails here. With a fourth patch that does not apply, the build exits
/// nonzero with Git's refusal, `configure` does not start, no entry stands at the prefix and the
/// record keeps its bytes. That build runs under `LC_ALL=de_DE.UTF-8` and the refusal is Git's
/// English text all the same: the script runs `git apply` in the C locale, where a host that
/// holds the German locale and Git's German texts would refuse in German.
#[test]
fn the_controlled_build_applies_the_patches_of_its_own_checkout_to_the_tree_s_files() {
    let lane = Lane::new();
    let patched = Patched::new(&lane, ":");
    let machine = machine();
    let head = record_head(&machine, HEADER_DIGEST);
    let krate = scratch_crate(&lane);
    let record = stub_record(&krate, &machine);
    written(&record, &head);
    let mut applied = vec![
        ("0001-top.patch", one_line_patch("top.c", "one", "two")),
        ("0002-sub.patch", one_line_patch("dpdk/sub.c", "one", "two")),
        (
            "0003 top again.patch",
            one_line_patch("top.c", "two", "three"),
        ),
    ];
    patch_set(&krate, &applied);
    // The second checkout holds a patch of its own, so a build that entered it would show
    // `top.c: other` to `configure` and write this record.
    let other = lane.path("other");
    let other_crate = scratch_crate_under(&other);
    let other_record = stub_record(&other_crate, &machine);
    written(&other_record, &head);
    let foreign = [("0001-top.patch", one_line_patch("top.c", "one", "other"))];
    patch_set(&other_crate, &foreign);
    // The entries name the second checkout and its crate, and the empty one the directory a
    // command stands in.
    let cdpath = std::env::join_paths([other.clone(), other_crate.clone(), PathBuf::new()])
        .unwrap_or_else(|error| panic!("{} cannot stand in CDPATH: {error}", other.display()));
    // Bash reads the file as the script starts. The last line keeps it from each shell the
    // script starts, the launcher's and the stand-ins' among them.
    let settings = lane.path("glob-settings.sh");
    written(
        &settings,
        "GLOBIGNORE='patches/*:*/patches/*:*.a'\nGLOBSORT=-name\nunset BASH_ENV\n",
    );
    let digest = patches_line(&applied);
    // A `cd` that searched the entry `.` would enter the started checkout and print the
    // directory: ahead of the first line `measure` prints, and into the bytes the `Patches`
    // line digests.
    let env = [
        ("CDPATH", OsStr::new(".")),
        ("BASH_ENV", settings.as_os_str()),
    ];
    let step = patched.measure(lane.dir(), &env);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(step.stdout.starts_with(&digest), "{}", step.stdout);
    let env = [
        ("CDPATH", cdpath.as_os_str()),
        ("BASH_ENV", settings.as_os_str()),
    ];
    let step = patched.build(lane.dir(), &env);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(read(&patched.seen), SEEN, "{}", step.stderr);
    let recorded = read(&record);
    assert!(recorded.contains(&digest), "{recorded}");
    assert_eq!(
        read(&other_record),
        head,
        "the build wrote the second checkout's record"
    );

    // The fixture tells an apply to the tree's files from an apply through the index.
    let copy = lane.path("copy");
    let words = [
        OsStr::new("-a"),
        patched.template.as_os_str(),
        copy.as_os_str(),
    ];
    ran("cp", &words, None);
    let sub = krate.join("native/patches/0002-sub.patch");
    let words = [OsStr::new("apply"), OsStr::new("--index"), sub.as_os_str()];
    let indexed = host_git(&lane, &patched.git, &copy, &words);
    assert_ne!(indexed.code, Some(0), "{}", indexed.stdout);
    let refusal = "dpdk/sub.c: does not exist in index";
    assert!(indexed.stderr.contains(refusal), "{}", indexed.stderr);

    removed(&patched.install);
    fs::remove_file(&patched.seen)
        .unwrap_or_else(|error| panic!("{}: {error}", patched.seen.display()));
    written(&record, &head);
    let miss = one_line_patch("top.c", "absent", "four");
    applied.push(("0004-miss.patch", miss));
    patch_set(&krate, &applied);
    let mut german = env.to_vec();
    german.push(("LC_ALL", OsStr::new("de_DE.UTF-8")));
    let step = patched.build(lane.dir(), &german);
    assert_ne!(step.code, Some(0), "{}", step.stdout);
    let refusal = "top.c: patch does not apply";
    assert!(step.stderr.contains(refusal), "{}", step.stderr);
    assert!(
        absent(&patched.seen),
        "configure started behind a patch that did not apply"
    );
    assert!(
        absent(&patched.install),
        "the stopped build left an entry at its prefix"
    );
    assert_eq!(read(&record), head, "the stopped build wrote its record");
}

/// A patch directory that `install.sh` cannot list is no empty patch set, and a patch it cannot
/// hash is no shorter one. With one patch in `native/patches`, `measure`, started by its relative
/// path, prints that patch's `Patches` line. Where the directory's mode keeps the process from
/// listing it, `measure` exits nonzero, names the patch set and prints no `Patches` line, and
/// `build` exits nonzero and names it: `configure` does not start, no entry stands at the prefix
/// and the record keeps its bytes. Both rows are left out with a line where the process lists a
/// directory of mode 0, as root does. `measure` exits nonzero and prints no `Patches` line where
/// the set holds a second patch that is a link to no file.
#[test]
fn a_patch_set_the_script_cannot_list_or_hash_refuses_the_measure_and_the_build() {
    let lane = Lane::new();
    let patched = Patched::new(&lane, ":");
    let machine = machine();
    let head = record_head(&machine, HEADER_DIGEST);
    let krate = scratch_crate(&lane);
    let record = stub_record(&krate, &machine);
    written(&record, &head);
    let one = [("0001-top.patch", one_line_patch("top.c", "one", "two"))];
    patch_set(&krate, &one);
    let step = patched.measure(lane.dir(), &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(
        step.stdout.starts_with(&patches_line(&one)),
        "{}",
        step.stdout
    );
    let refused = |step: &Run, refusal: &str, row: &str| {
        assert_ne!(step.code, Some(0), "{row}: {}", step.stdout);
        assert!(step.stderr.contains(refusal), "{row}: {}", step.stderr);
        assert!(!step.stdout.contains("Patches: "), "{row}: {}", step.stdout);
    };
    let unread = "install.sh: reading the patch set under ";

    let directory = krate.join("native/patches");
    let mode = |bits: u32| {
        fs::set_permissions(&directory, fs::Permissions::from_mode(bits))
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    };
    mode(0o000);
    let closed = fs::read_dir(&directory).is_err();
    let measured = patched.measure(lane.dir(), &[]);
    let built = patched.build(lane.dir(), &[]);
    // The mode goes back ahead of the assertions, so the lane's removal lists the directory.
    mode(0o700);
    if closed {
        refused(&measured, unread, "measure of a directory of mode 0");
        let unlisted = "native/patches cannot be read as a patch set";
        refused(&built, unlisted, "build of a directory of mode 0");
        assert!(
            absent(&patched.seen),
            "configure started behind a patch directory of mode 0"
        );
        assert!(
            absent(&patched.install),
            "the refused build left an entry at its prefix"
        );
        assert_eq!(read(&record), head, "the refused build wrote its record");
    } else {
        eprintln!("the process lists a directory of mode 0; its rows are left out");
    }

    linked(Path::new("nowhere"), &directory.join("0002-gone.patch"));
    let step = patched.measure(lane.dir(), &[]);
    refused(
        &step,
        unread,
        "measure of a patch that is a link to no file",
    );
}

/// `install.sh build` copies its patch set by the path from the directory it stands in and keeps
/// the crate's path of its start for the measurement, so it refuses to record where the checkout
/// it was started in is renamed under it and another takes its path. The stand-in `git` makes
/// both moves as it answers `clone`: the started checkout goes to `moved` and a decoy, whose one
/// patch has the started checkout's patch name and other text, to `started`. `configure` finds
/// the started checkout's patch applied and not the decoy's. The build then exits nonzero, since
/// the crate at the path of its start holds other patches than it applied, and neither
/// checkout's record changes.
#[test]
fn the_controlled_build_refuses_to_record_where_another_checkout_takes_its_path() {
    let lane = Lane::new();
    let (started, moved, decoy) = (lane.path("started"), lane.path("moved"), lane.path("decoy"));
    let cloned = format!(
        "mv {started} {moved} && mv {decoy} {started}",
        started = shell_word(&started),
        moved = shell_word(&moved),
        decoy = shell_word(&decoy),
    );
    let patched = Patched::new(&lane, &cloned);
    let machine = machine();
    let head = record_head(&machine, HEADER_DIGEST);
    let krate = scratch_crate_under(&started);
    written(&stub_record(&krate, &machine), &head);
    let own = [("0001-top.patch", one_line_patch("top.c", "one", "two"))];
    patch_set(&krate, &own);
    let decoy_crate = scratch_crate_under(&decoy);
    written(&stub_record(&decoy_crate, &machine), &head);
    let foreign = [("0001-top.patch", one_line_patch("top.c", "one", "other"))];
    patch_set(&decoy_crate, &foreign);
    let step = patched.build(&started, &[]);
    let seen = "top.c: two\ndpdk/sub.c: one\nindex of .: as cloned\nindex of dpdk: as cloned\n";
    assert_eq!(read(&patched.seen), seen, "{}", step.stderr);
    assert_ne!(step.code, Some(0), "{}", step.stdout);
    let refusal = "native/patches holds other patches than the build applied";
    assert!(step.stderr.contains(refusal), "{}", step.stderr);
    for (root, what) in [(&moved, "the started"), (&started, "the decoy")] {
        assert_eq!(
            read(&stub_record(&root.join("crates/spdk-sys"), &machine)),
            head,
            "the refused build wrote the record of {what} checkout"
        );
    }
}

/// Where `build` calls `record`, `record` compares the install's `build.txt` with the file the
/// build wrote in its scratch tree ahead of its first read and again ahead of its write, and reads
/// the lineage from the scratch tree's file. The stand-in `pkg-config`, which `record` starts
/// between the two comparisons, appends an empty line to the install's `build.txt` on its first
/// start: the file's lineage lines stay those the build measured, and its bytes are no longer the
/// ones the build wrote. `build` exits 1 at the second comparison and leaves the record as it
/// stood.
#[test]
fn the_controlled_build_refuses_a_build_txt_that_changed_between_record_s_two_comparisons() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let install = lane.path("install");
    let staged = lane.path("staged");
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    build_stand_ins(&lane, CONFIGURE, MAKE);
    let krate = scratch_crate(&lane);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    written(&record, record_head(&machine, HEADER_DIGEST));
    let resolved = fs::canonicalize(lane.dir())
        .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
        .join("install");
    if !in_list(&install) || !in_list(&resolved) {
        eprintln!("skipped: the lane's directory holds a byte outside the tool's list");
        return;
    }
    let used = if plain(&install) {
        install.clone()
    } else {
        resolved
    };
    let real = lane.bin().join("pkg-config-of-the-install");
    fs::rename(lane.bin().join("pkg-config"), &real)
        .unwrap_or_else(|error| panic!("{}: {error}", real.display()));
    let marker = lane.path("appended");
    let hook = format!(
        "#!/usr/bin/env bash\n[ -e {marker} ] || {{ : > {marker}; echo >> {built}; }}\nexec {real} \"$@\"\n",
        marker = shell_word(&marker),
        built = shell_word(&used.join("share/spdk-sys/build.txt")),
        real = shell_word(&real),
    );
    executable(&lane.bin().join("pkg-config"), &hook);
    let scratch = lane.path("build-tmp");
    made(&scratch);
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&install)
        .arg("--target-arch=stub")
        .env("SPDK_PKG_CONFIG_PATH", used.join("lib/pkgconfig"))
        .env("TMPDIR", &scratch);
    let step = lane.run(command);
    assert!(
        marker.exists(),
        "record started no pkg-config: {}",
        step.stderr
    );
    refused(&step, " holds other bytes than this build wrote");
    assert_eq!(
        read(&record),
        record_head(&machine, HEADER_DIGEST),
        "the refused build wrote the record"
    );
    let built = read(&install.join("share/spdk-sys/build.txt"));
    assert!(built.ends_with("\n\n"), "{built:?}");
}

/// The stand-in `configure` keeps its `--prefix`, as SPDK's keeps it for the install.
const KEEPING_CONFIGURE: &str = concat!(
    "#!/bin/sh\n",
    "for word; do case $word in --prefix=*) echo \"${word#--prefix=}\" > configured ;; esac; done\n",
);

/// The stand-in `make install` copies the lane's `staged` directory as [`MAKE`] does and writes a
/// header that holds the configured prefix, as the installed `rte_build_config.h` does.
const PREFIXED_MAKE: &str = concat!(
    "#!/usr/bin/env bash\n",
    "[ \"$1\" = install ] || exit 0\n",
    "into=${2#DESTDIR=}$(cat configured)\n",
    "mkdir -p \"$into\" && cp -a \"$(dirname \"$0\")/../staged\"/. \"$into\"/ ",
    "&& cp configured \"$into/include/prefix.h\"\n",
);

/// A record's header digest covers a header that holds the prefix `configure` got. A PREFIX that
/// is a link to an empty directory is configured as spelled, so the build through the link passes
/// `record` against the digest of an install configured at that spelling, and one configured at
/// the link's target would be refused there.
#[test]
fn the_controlled_build_through_a_linked_prefix_meets_the_record_of_its_spelling() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let install = lane.path("install");
    let staged = lane.path("staged");
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    made(&install);
    let link = lane.path("linked");
    linked(&install, &link);
    if !plain(&link) || !in_list(&link) || !in_list(&fs::canonicalize(&link).unwrap()) {
        eprintln!("skipped: the lane's directory is no plain spelling of listed bytes");
        return;
    }
    let (spdk, _) = build_stand_ins(&lane, KEEPING_CONFIGURE, PREFIXED_MAKE);
    // This stand-in answers under either spelling of the install, so `record` reaches the digest.
    let answers = lane.bin().join("pkg-config");
    let guard = "[ \"$PKG_CONFIG_LIBDIR\" = \"$SPDK_PKG_CONFIG_PATH\" ] || exit 1\n";
    let unguarded = read(&answers);
    assert!(unguarded.contains(guard), "{unguarded}");
    written(&answers, unguarded.replace(guard, ""));
    let krate = scratch_crate(&lane);
    // The stand-in digest reads the header that holds the configured prefix.
    let digest = "#!/usr/bin/env bash\nsha256sum < \"$1/prefix.h\" | cut -c1-64\n";
    executable(&krate.join("native/header-digest.sh"), digest);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    let spelled = format!("{}\n", link.display());
    written(
        &record,
        record_head(&machine, &hexdigest(spelled.as_bytes())),
    );
    let scratch = lane.path("build-tmp");
    made(&scratch);
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&link)
        .env("SPDK_PKG_CONFIG_PATH", link.join("lib/pkgconfig"))
        .env("TMPDIR", &scratch);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(read(&install.join("include/prefix.h")), spelled);
    let inputs = read(&install.join("share/spdk-sys/build-inputs.txt"));
    let option = format!("configure --prefix={}\n", link.display());
    assert!(inputs.contains(&option), "{inputs}");
    let recorded = read(&record);
    assert!(
        recorded.contains(&format!("Source: SPDK {spdk} ")),
        "{recorded}"
    );
    let digest = format!("Build inputs: {}\n", hexdigest(inputs.as_bytes()));
    assert!(recorded.contains(&digest), "{recorded}");
    // The second build installs into an empty directory through the same link. `measure` starts
    // `paste` once the build has copied its stage and compared PREFIX for the last time, and the
    // stand-in points the link at the first install before it starts the `paste` behind the
    // lane's `bin/` on `PATH`.
    let second = lane.path("second");
    made(&second);
    fs::remove_file(&link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
    linked(&second, &link);
    let head = record_head(&machine, &hexdigest(spelled.as_bytes()));
    written(&record, &head);
    let turn = format!(
        "#!/usr/bin/env bash\nln -sfn {} {}\nPATH=${{PATH#*:}} exec paste \"$@\"\n",
        shell_word(&install),
        shell_word(&link)
    );
    executable(&lane.bin().join("paste"), &turn);
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&link)
        .env("SPDK_PKG_CONFIG_PATH", link.join("lib/pkgconfig"))
        .env("TMPDIR", &scratch);
    let step = lane.run(command);
    assert_ne!(step.code, Some(0), "{}", step.stderr);
    let reason = format!(
        "install.sh: {} no longer names the directory the build installed into",
        link.display()
    );
    assert!(step.stderr.contains(&reason), "{}", step.stderr);
    assert_eq!(
        read(&record),
        head,
        "the record holds another install's lineage"
    );
    let made_inputs = read(&second.join("share/spdk-sys/build-inputs.txt"));
    assert!(made_inputs.contains(&option), "{made_inputs}");
    assert!(
        second.join("share/spdk-sys/build.txt").is_file(),
        "the build measured the directory it installed into ahead of the refusal"
    );
}

/// After `git apply` reads the patch, each non-`install` call to the stand-in `make` appends
/// `+later` to the patch. An `install` call copies the staged files as [`MAKE`] does.
fn changing_make(patch: &Path) -> String {
    format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "[ \"$1\" = install ] || {{ echo '+later' >> {patch}; exit 0; }}\n",
            "into=${{2#DESTDIR=}}$(cat configured)\n",
            "mkdir -p \"$into\" && cp -a \"$(dirname \"$0\")/../staged\"/. \"$into\"/\n",
        ),
        patch = shell_word(patch)
    )
}

/// The `Patches` line of a lineage names the patch bytes `git apply` read. A patch that changes
/// in the crate after the apply ends the build with the record unchanged.
#[test]
fn the_controlled_build_refuses_a_patch_set_that_changed_behind_its_apply() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let install = lane.path("install");
    let staged = lane.path("staged");
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    let krate = scratch_crate(&lane);
    made(&krate.join("native/patches"));
    let patch = krate.join("native/patches/0001-fix.patch");
    written(&patch, PATCH);
    build_stand_ins(&lane, CONFIGURE, &changing_make(&patch));
    let machine = machine();
    let record = stub_record(&krate, &machine);
    let head = record_head(&machine, HEADER_DIGEST);
    written(&record, &head);
    let scratch = lane.path("build-tmp");
    made(&scratch);
    let resolved = fs::canonicalize(lane.dir())
        .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
        .join("install");
    if !in_list(&install) || !in_list(&resolved) {
        eprintln!("skipped: the lane's directory holds a byte outside the tool's list");
        return;
    }
    let used = if plain(&install) { &install } else { &resolved };
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&install)
        .env("SPDK_PKG_CONFIG_PATH", used.join("lib/pkgconfig"))
        .env("TMPDIR", &scratch);
    let step = lane.run(command);
    assert_ne!(step.code, Some(0), "{}", step.stderr);
    assert!(
        step.stderr
            .contains("native/patches holds other patches than the build applied"),
        "{}",
        step.stderr
    );
    assert_eq!(read(&record), head, "the record holds a lineage");
    assert!(
        absent(&install.join("share/spdk-sys/build.txt")),
        "the refused build left its build.txt"
    );
    assert_eq!(read(&patch), format!("{PATCH}+later\n"));
}

/// `install.sh record` exits 1 on an install without `build.txt`, on a `build.txt` whose
/// measurement differs from the install's, and on a record whose header digest differs from the
/// digest of the install's headers. On a digest mismatch, `install.sh record` reports both
/// digests and preserves the record's lineage. On a record whose target line and header digest
/// are the install's it exits 0 and writes the record's head, the `Source` line of `build.txt`
/// and the install's measurement in place of the old lineage. It exits 1 on a record whose target
/// line names another `-march` or a flag between the include root and `-include`. The first refusal
/// leaves no entry at `share/spdk-sys` under the install, and each refusal leaves the record's
/// bytes as they were. `install.sh record` rejects a `build.txt` whose `Compilers` line, first
/// `Archive` digest or `Build inputs` digest differs from the install's measurement.
#[test]
fn the_controlled_build_writes_the_lineage_and_only_from_its_own_record() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let krate = scratch_crate(&lane);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    let head = record_head(&machine, HEADER_DIGEST);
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
    let refused_keeping = |reason: &str| {
        let before = bytes(&record);
        refused(&run(), reason);
        let after = bytes(&record);
        assert!(after == before, "{reason}: the refusal changed the record");
    };
    refused_keeping("only the controlled build writes a lineage");
    let share = install.join("share/spdk-sys");
    assert!(
        absent(&share),
        "the refused record made {}",
        share.display()
    );
    recorded_inputs(&install);
    let made_inputs = !absent(&share);
    assert!(made_inputs, "recorded_inputs made no {}", share.display());
    let measure = lineage_of(&lane, &script);
    let build = install.join("share/spdk-sys/build.txt");
    let archive = measure
        .split("Archive: ")
        .nth(1)
        .expect("the measurement names an archive");
    let inputs = measure
        .split("Build inputs: ")
        .nth(1)
        .expect("the measurement names its build inputs");
    let flipped = |digest: &str| {
        let first = if digest.starts_with('0') { "1" } else { "0" };
        format!("{first}{}", &digest[1..64])
    };
    let others = [
        measure.replace("Compilers: ", "Compilers: x;"),
        measure.replacen(&archive[..64], &flipped(archive), 1),
        measure.replacen(&inputs[..64], &flipped(inputs), 1),
    ];
    let (spdk, dpdk) = (script_pin("SPDK_COMMIT"), script_pin("DPDK_COMMIT"));
    let source = format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    for other in others {
        assert_ne!(other, measure, "the row changes the measurement");
        written(&build, format!("{source}{other}"));
        refused_keeping("measures other than its controlled build");
    }
    for unpinned in [
        "Source: SPDK a DPDK b\n".to_owned(),
        source.replace(&dpdk, &"0".repeat(40)),
        source.replace(&spdk, &"0".repeat(40)),
        source.replace(" DPDK ", "  DPDK "),
    ] {
        assert_ne!(unpinned, source, "the row changes the Source line");
        written(&build, format!("{unpinned}{measure}"));
        let reason = format!("not the pinned SPDK {spdk} and DPDK {dpdk}");
        refused_keeping(&reason);
    }
    written(&build, format!("{source}{measure}"));
    let digest = "1".repeat(64);
    written(
        &record,
        format!("{}{old}", head.replace(HEADER_DIGEST, &digest)),
    );
    let reason = format!(
        "records headers with digest {digest}, and this install's headers digest {HEADER_DIGEST}; \
         run regenerate.sh against this install, then install.sh record"
    );
    refused_keeping(&reason);
    let kept = read(&record);
    assert!(
        kept.contains(old),
        "the refused record lost its lineage: {kept}"
    );
    written(&record, format!("{head}{old}{gone}"));
    // `record` requires the checkout's record path to name a regular file directly.
    let aside = krate.join("src/generated/aside");
    fs::rename(&record, &aside).unwrap_or_else(|error| panic!("{}: {error}", aside.display()));
    linked(&aside, &record);
    let before = bytes(&aside);
    refused(
        &run(),
        "is a link; record rewrites a regular file of this checkout",
    );
    assert!(
        bytes(&aside) == before,
        "the refusal wrote through the link"
    );
    removed(&record);
    fs::rename(&aside, &record).unwrap_or_else(|error| panic!("{}: {error}", record.display()));
    // The stand-in digest lists the variables it starts under and then answers by `ANSWER`.
    let digest_script = krate.join("native/header-digest.sh");
    let reached = lane.path("digest-environment");
    let startup = lane.path("startup.sh");
    written(&startup, "[[ $0 != */header-digest.sh ]] || echo startup\n");
    let listing = format!(
        "#!/usr/bin/env bash\ncompgen -e > {}\necho \"${{ANSWER-{HEADER_DIGEST}}}\"\n",
        shell_word(&reached)
    );
    executable(&digest_script, &listing);
    let mut command = lane.command("bash");
    command
        .arg(&script)
        .arg("record")
        .arg(&install)
        .env("SPDK_PKG_CONFIG_PATH", install.join("lib/pkgconfig"))
        .env("ANSWER", "0")
        .env("CPATH", lane.path("elsewhere"))
        .env("BASH_ENV", &startup);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let reached: Vec<String> = read(&reached).lines().map(str::to_owned).collect();
    let outside: Vec<&String> = reached
        .iter()
        .filter(|name| !KEPT.contains(&name.as_str()) && !SHELL_SET.contains(&name.as_str()))
        .collect();
    assert!(
        outside.is_empty() && reached.iter().any(|name| name == "PATH"),
        "the header digest started under {outside:?} beside the tool's KEPT: {reached:?}"
    );
    written(&record, format!("{head}{old}{gone}"));
    let upper = "A".repeat(64);
    for answer in ["", "2222", upper.as_str()] {
        let script = format!("#!/usr/bin/env bash\necho '{answer}'\n");
        executable(&digest_script, &script);
        refused_keeping("which is no SHA-256 digest");
    }
    let digest = format!("#!/usr/bin/env bash\necho {HEADER_DIGEST}\n");
    executable(&digest_script, &digest);
    // Replacing the record preserves its original bytes at `second`.
    let second = lane.path("second-name");
    fs::hard_link(&record, &second).unwrap_or_else(|error| panic!("{}: {error}", second.display()));
    let step = run();
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let rewritten = read(&record);
    assert_eq!(rewritten, format!("{head}{source}{measure}"));
    assert_eq!(
        read(&second),
        format!("{head}{old}{gone}"),
        "record wrote through the record's second hard link"
    );
    assert_eq!(
        entries(&krate.join("src/generated")),
        [OsString::from("installs")],
        "record left its temporary file"
    );
    let digest = hexdigest(&bytes(&install.join("lib/librte_eal.a")));
    let line = format!("Archive: {digest}  librte_eal.a\n");
    assert!(rewritten.contains(&line), "{rewritten}");
    let appended = rewritten.contains("libgone.a");
    assert!(!appended, "the record keeps the old lineage: {rewritten}");
    written(&record, head.replace("-march=stub", "-march=other"));
    refused_keeping("-march=other -mrtm -Inative`, not this install's");
    let between = "-I/elsewhere/include -DNDEBUG -include";
    written(
        &record,
        head.replace("-I/elsewhere/include -include", between),
    );
    let reason = "-DNDEBUG -include rte_config.h -march=stub -mrtm -Inative`, not this install's";
    refused_keeping(reason);
}

#[test]
fn record_stops_at_a_failed_scratch_step_of_its_own_and_of_its_measure() {
    if rustix::process::geteuid().is_root() {
        eprintln!(
            "skipped: this user can write the root directory, where a measure with no scratch \
             directory writes its files"
        );
        return;
    }
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let stand_in = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "[ \"${{1-}}\" = -d ] || exec {real} \"$@\"\n",
            "if [ -e \"$RECORD_MADE_ITS_DIRECTORY\" ]; then\n",
            "  [ \"$MEASURE_STEP\" != fails ] || {{ echo 'mktemp: the stand-in makes no second directory' >&2; exit 1; }}\n",
            "  exec {real} \"$@\"\n",
            "fi\n",
            ": > \"$RECORD_MADE_ITS_DIRECTORY\"\n",
            "made=$({real} \"$@\") || exit\n",
            "[ \"$MEASURE_STEP\" != refused ] || chmod 0775 \"$TMPDIR\" || exit\n",
            "echo \"$made\"\n",
        ),
        real = shell_word(&executable_on("mktemp", &own_path())),
    );
    executable(&lane.bin().join("mktemp"), &stand_in);
    let krate = scratch_crate(&lane);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    let head = record_head(&machine, HEADER_DIGEST);
    let install = lane.path("install");
    let script = krate.join("native/install.sh");
    recorded_inputs(&install);
    let measure = lineage_of(&lane, &script);
    let (spdk, dpdk) = (script_pin("SPDK_COMMIT"), script_pin("DPDK_COMMIT"));
    let source = format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    written(
        &install.join("share/spdk-sys/build.txt"),
        format!("{source}{measure}"),
    );
    let run = |measure_step: &str, mode: u32| {
        written(&record, &head);
        let parent = lane.path(&format!("scratch-{measure_step}"));
        directory(&parent, mode);
        let marker = lane.path(&format!("made-{measure_step}"));
        let mut command = lane.command("bash");
        command
            .arg(&script)
            .arg("record")
            .arg(&install)
            .env("SPDK_PKG_CONFIG_PATH", install.join("lib/pkgconfig"))
            .env("TMPDIR", &parent)
            .env("RECORD_MADE_ITS_DIRECTORY", &marker)
            .env("MEASURE_STEP", measure_step);
        let step = lane.run(command);
        assert_eq!(
            entries(&parent),
            Vec::<OsString>::new(),
            "{measure_step}: record left an entry in its scratch parent: {}",
            step.stderr
        );
        (step, parent, marker.exists())
    };
    let (step, _, made_its_directory) = run("runs", 0o700);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(made_its_directory, "record started no mktemp -d");
    assert_eq!(read(&record), format!("{head}{source}{measure}"));
    for (measure_step, mode, makes_its_directory) in [
        ("unreached", 0o775, false),
        ("refused", 0o700, true),
        ("fails", 0o700, true),
    ] {
        let (step, parent, made_its_directory) = run(measure_step, mode);
        let line = if measure_step == "fails" {
            "mktemp: the stand-in makes no second directory".to_owned()
        } else {
            format!(
                "native-install: the scratch directory {} is writable by its group or by other \
                 users and has no sticky bit",
                parent.display()
            )
        };
        refused(&step, &line);
        assert_eq!(
            made_its_directory, makes_its_directory,
            "{measure_step}: whether record started mktemp -d: {}",
            step.stderr
        );
        for behind in ["hashing the archives", "/digests", "/archives"] {
            assert!(
                !step.stderr.contains(behind),
                "{measure_step}: measure went on to {behind}: {}",
                step.stderr
            );
        }
        assert_eq!(
            read(&record),
            head,
            "{measure_step}: the refusal changed the record"
        );
    }
}

fn mode_of(path: &Path) -> u32 {
    let status =
        fs::symlink_metadata(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    status.permissions().mode() & 0o7777
}

/// The stand-in `make install` of the default-ACL case and of the held-identity case writes two
/// modes to the lane's `stage-modes`: the one of its `DESTDIR` and the one of the stage's PREFIX,
/// both directories `build` made. It copies the entries of the lane's `staged` directory into the
/// stage's PREFIX, whose own mode it leaves as `build` made it, and then runs the lane's `staging`
/// file, where the case wrote one, with `stage` naming `DESTDIR` and `into` the stage's PREFIX.
const NOTING_MAKE: &str = concat!(
    "#!/usr/bin/env bash\n",
    "[ \"$1\" = install ] || exit 0\n",
    "lane=$(dirname \"$0\")/..\n",
    "stage=${2#DESTDIR=}\n",
    "into=$stage$(cat configured)\n",
    "stat -c %a \"$stage\" \"$into\" > \"$lane/stage-modes\" || exit\n",
    "cp -a \"$lane/staged\"/* \"$into\"/ || exit\n",
    "[ ! -f \"$lane/staging\" ] || . \"$lane/staging\"\n",
);

/// `default_acl` gives `directory` a default ACL whose group entry holds write access and returns
/// whether a directory that a plain `mkdir` then makes there under a umask of 022 is writable by
/// its group. It returns false where `setfacl` cannot be started or exits nonzero, as on a file
/// system that keeps no ACL.
fn default_acl(directory: &Path) -> bool {
    let mut granting = Command::new("sh");
    let script = "exec setfacl -d -m g::rwx \"$1\"";
    granting.args(["-c", script, "sh"]).arg(directory);
    if !bounded(granting, LIMIT).status.success() {
        return false;
    }
    let probe = directory.join("probe");
    let words = ["-c", "umask 022 && mkdir \"$1\"", "sh"].map(OsStr::new);
    ran("sh", &[&words[..], &[probe.as_os_str()]].concat(), None);
    let inherited = mode_of(&probe) & 0o020 != 0;
    fs::remove_dir(&probe).unwrap_or_else(|error| panic!("{}: {error}", probe.display()));
    inherited
}

/// `shared` returns each entry at or below `root`, other than a link, whose mode holds a group or
/// other write bit, with that mode.
fn shared(root: &Path) -> Vec<(PathBuf, u32)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let status = fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        if status.is_symlink() {
            continue;
        }
        let mode = status.permissions().mode() & 0o7777;
        if mode & 0o022 != 0 {
            found.push((path.clone(), mode));
        }
        if status.is_dir() {
            pending.extend(entries(&path).into_iter().map(|name| path.join(name)));
        }
    }
    found
}

/// Under a `TMPDIR` of mode 0700 whose default ACL gives its group write access, the directories
/// `build` makes for its stage are writable by that group, which the stand-in `make install` notes
/// of its `DESTDIR` and of the stage's PREFIX. `build` reads the modes of the entries below the
/// stage's PREFIX, the set its copy takes: it exits 0, writes the record's lineage, and no entry
/// at or below the made PREFIX, other than a link, holds a group or other write bit. A staged
/// directory its group can write, and a staged file two directories down that others can write,
/// each end `build` at exit 1 ahead of the copy, with PREFIX not made and the record as it stood.
/// The case is skipped with a line where `setfacl` gives a new directory no group write access.
#[test]
fn the_controlled_build_passes_under_a_tmpdir_whose_default_acl_gives_its_group_write_access() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let install = lane.path("install");
    let staged = lane.path("staged");
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    build_stand_ins(&lane, CONFIGURE, NOTING_MAKE);
    let krate = scratch_crate(&lane);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    let head = record_head(&machine, HEADER_DIGEST);
    written(&record, &head);
    let resolved = fs::canonicalize(lane.dir())
        .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
        .join("install");
    if !in_list(&install) || !in_list(&resolved) {
        eprintln!("skipped: the lane's directory holds a byte outside the tool's list");
        return;
    }
    let used = if plain(&install) { &install } else { &resolved };
    let scratch = lane.path("build-tmp");
    made(&scratch);
    if !default_acl(&scratch) {
        eprintln!("skipped: no default ACL gives a new directory group write access here");
        return;
    }
    assert_eq!(mode_of(&scratch), 0o700, "the scratch directory's own mode");
    let build = || {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
            .env("SPDK_PKG_CONFIG_PATH", used.join("lib/pkgconfig"))
            .env("TMPDIR", &scratch);
        lane.run(command)
    };
    let step = build();
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let noted = read(&lane.path("stage-modes"));
    let modes: Vec<u32> = noted
        .lines()
        .map(|mode| u32::from_str_radix(mode, 8))
        .collect::<Result<_, _>>()
        .unwrap_or_else(|error| panic!("the stage's modes {noted:?}: {error}"));
    assert!(
        modes.len() == 2 && modes.iter().all(|mode| mode & 0o020 != 0),
        "the stage directories `build` made have the modes {noted:?}, and the group writes both \
         under the default ACL"
    );
    assert!(
        install.join("lib/librte_eal.a").is_file(),
        "the made PREFIX holds no archive"
    );
    let open = shared(&install);
    assert!(open.is_empty(), "the made PREFIX holds {open:?}");
    let recorded = read(&record);
    assert!(recorded.contains("\nSource: SPDK "), "{recorded}");
    let none: Vec<OsString> = Vec::new();
    assert_eq!(entries(&scratch), none, "TMPDIR holds the build's tree");
    let rows = [
        (
            "a directory its group can write",
            "mkdir \"$into/shared\" && chmod 0775 \"$into/shared\"\n",
        ),
        (
            "a file others can write, two directories down",
            "chmod 0646 \"$into/include/spdk/version.h\"\n",
        ),
    ];
    for (row, staging) in rows {
        removed(&install);
        written(&record, &head);
        written(&lane.path("staging"), staging);
        let step = build();
        let reason =
            "install.sh: the stage holds an entry whose mode lets its group or others write it";
        assert_eq!(step.code, Some(1), "{row}: {}", step.stderr);
        assert!(step.stderr.contains(reason), "{row}: {}", step.stderr);
        assert!(absent(&install), "{row}: the refused build made PREFIX");
        assert_eq!(
            read(&record),
            head,
            "{row}: the refused build wrote the record"
        );
        assert_eq!(
            entries(&scratch),
            none,
            "{row}: TMPDIR holds the refused build's tree"
        );
    }
}

/// `build` hands `record` the device and inode of the directory it installed into, which it
/// notes in the file `held` of its scratch tree, and `record` runs its two identity comparisons
/// for a nonempty note alone. The stand-in `make install` puts a link to `/dev/null` at that
/// name, so the note's write passes and its read gives no line. `build` exits 1 at that read with
/// the install made and the record as it stood. Without the link the same build exits 0 and
/// writes the record's lineage.
#[test]
fn the_controlled_build_stops_ahead_of_record_where_its_held_identity_reads_empty() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    stand_in_pkg_config(&lane);
    let install = lane.path("install");
    let staged = lane.path("staged");
    fs::rename(&install, &staged).unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
    build_stand_ins(&lane, CONFIGURE, NOTING_MAKE);
    let krate = scratch_crate(&lane);
    let machine = machine();
    let record = stub_record(&krate, &machine);
    let head = record_head(&machine, HEADER_DIGEST);
    written(&record, &head);
    let resolved = fs::canonicalize(lane.dir())
        .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
        .join("install");
    if !in_list(&install) || !in_list(&resolved) {
        eprintln!("skipped: the lane's directory holds a byte outside the tool's list");
        return;
    }
    let used = if plain(&install) { &install } else { &resolved };
    let scratch = lane.path("build-tmp");
    made(&scratch);
    let build = || {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
            .env("SPDK_PKG_CONFIG_PATH", used.join("lib/pkgconfig"))
            .env("TMPDIR", &scratch);
        lane.run(command)
    };
    let staging = lane.path("staging");
    written(&staging, "ln -s /dev/null \"${stage%/stage}/held\"\n");
    let step = build();
    refused(
        &step,
        "install.sh: the build's note of the directory it installed into cannot be read whole",
    );
    assert!(
        install.join("share/spdk-sys/build.txt").is_file(),
        "the build stopped ahead of its install: {}",
        step.stderr
    );
    assert_eq!(read(&record), head, "the refused build wrote the record");
    let none: Vec<OsString> = Vec::new();
    assert_eq!(
        entries(&scratch),
        none,
        "TMPDIR holds the refused build's tree"
    );
    removed(&install);
    fs::remove_file(&staging).unwrap_or_else(|error| panic!("{}: {error}", staging.display()));
    let step = build();
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let recorded = read(&record);
    assert!(recorded.contains("\nSource: SPDK "), "{recorded}");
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
    stand_in_install(&lane, &[&spdk[..], &rte[..], &isal[..]].concat());
    let lib = lane.path("install/lib");
    let listed = || {
        let mut names: Vec<String> = entries(&lib)
            .into_iter()
            .map(|name| name.into_string().expect("the name is UTF-8"))
            .filter(|name| name.ends_with(".a"))
            .collect();
        names.sort();
        names
    };
    let stamp = lane.path("stamp.c");
    let object = lane.path("stamp.o");
    for (index, name) in listed().iter().enumerate() {
        written(&stamp, format!("int stamp_{index};\n"));
        compiled(&lane, &stamp, &object);
        let archive = lib.join(name);
        ran(
            "ar",
            &[OsStr::new("r"), archive.as_os_str(), object.as_os_str()],
            Some(&lane.path("tmp")),
        );
    }
    let script = top().join(INSTALL);
    let step = measured(&lane, &script, &[("LC_ALL", "en_US.UTF-8")]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let digest: BTreeMap<String, String> = listed()
        .into_iter()
        .map(|name| {
            let sum = hexdigest(&bytes(&lib.join(&name)));
            (name, sum)
        })
        .collect();
    let distinct: BTreeSet<&String> = digest.values().collect();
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
    let configured = "#define SPDK_CONFIG_ARCH stub\n#define RTE_MACHINE stub\n";
    assert_eq!(lane.read("native-configure.txt"), configured);
    let configure = hexdigest(configured.as_bytes());
    let compilers = format!(r"\nCompilers: (GCC|clang)[^\n]*\nConfigure: {configure}\n");
    let compilers = Regex::new(&compilers).expect("the pattern compiles");
    assert!(compilers.is_match(&step.stdout), "{}", step.stdout);
    let lines = step.stdout.lines();
    let configures = lines.filter(|line| line.starts_with("Configure: ")).count();
    assert_eq!(configures, 1, "{}", step.stdout);
}

/// `measure` prints `Build inputs:` with the SHA-256 of the file's bytes where each configure
/// option and make variable stands on a line of its own, extra leading lines and a missing final
/// line feed included. It prints `stale` where the file lacks any one of its lines, carries a
/// trailing space on its first option or ends its lines with CRLF, and `unrecorded` where the file
/// is absent. A `measure` whose `BASH_ENV` defines `trap` as a no-op function leaves its tree in
/// `lane.path("tmp")`, the `TMPDIR` of its start.
#[test]
fn measure_digests_build_inputs_naming_every_input_and_marks_others_stale() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
    let install = lane.path("install");
    recorded_inputs(&install);
    let inputs = install.join("share/spdk-sys/build-inputs.txt");
    let whole = read(&inputs);
    let lines: Vec<&str> = whole.lines().collect();
    let option = lines[0];
    let first = format!("{option}\n");
    let mut rows = vec![
        ("whole".to_owned(), whole.clone(), None),
        (
            "without its last line feed".to_owned(),
            whole.trim_end_matches('\n').to_owned(),
            None,
        ),
        (
            "behind two extra lines".to_owned(),
            format!("extra\n\n{whole}"),
            None,
        ),
        (
            "with a trailing space".to_owned(),
            whole.replace(&first, &format!("{option} \n")),
            Some("stale"),
        ),
        (
            "with CRLF".to_owned(),
            whole.replace('\n', "\r\n"),
            Some("stale"),
        ),
    ];
    for (index, line) in lines.iter().enumerate() {
        let rest = lines.iter().enumerate().filter(|(at, _)| *at != index);
        let text: String = rest.map(|(_, line)| format!("{line}\n")).collect();
        rows.push((format!("without {line}"), text, Some("stale")));
    }
    let makes = lines
        .iter()
        .filter(|line| line.starts_with("make "))
        .count();
    assert_eq!(makes, 2, "build-inputs.txt holds {makes} make lines, not 2");
    let script = top().join(INSTALL);
    for (name, text, expected) in rows {
        written(&inputs, &text);
        let step = measured(&lane, &script, &[]);
        assert_eq!(step.code, Some(0), "{name}: {}", step.stderr);
        let value = expected.map_or_else(|| hexdigest(text.as_bytes()), str::to_owned);
        let line = format!("\nBuild inputs: {value}\n");
        assert!(
            step.stdout.contains(&line),
            "{name}: expected {line:?} in {}",
            step.stdout
        );
    }
    fs::remove_file(&inputs).unwrap_or_else(|error| panic!("{}: {error}", inputs.display()));
    let step = measured(&lane, &script, &[]);
    let line = "\nBuild inputs: unrecorded\n";
    assert!(step.stdout.contains(line), "{}", step.stdout);
    let hook = lane.path("no-trap.sh");
    written(&hook, "trap() { :; }\n");
    let hook = hook.to_str().expect("the hook path is UTF-8");
    let tmp = lane.path("tmp");
    let none: Vec<OsString> = Vec::new();
    assert_eq!(entries(&tmp), none, "the lane's tmp holds an earlier tree");
    let untrapped = [("BASH_ENV", "$STUB_HOOK"), ("STUB_HOOK", hook)];
    let step = measured(&lane, &script, &untrapped);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let left = entries(&tmp);
    assert!(
        !left.is_empty(),
        "the untrapped measure left no tree in the lane's tmp"
    );
}
