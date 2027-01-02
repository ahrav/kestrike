//! Cases of the native install script `crates/spdk-sys/native/install.sh`, of the header digest
//! script `crates/spdk-sys/native/header-digest.sh` and of the lineage check
//! of the lane's `preflight`; the exchange case also starts the generator digest script
//! `crates/spdk-sys/native/generator-digest.sh`. Each case builds a stand-in install under a
//! [`Lane`]'s scratch
//! directory. A start of the install script's `measure` takes the test process's own environment
//! through [`bounded`], and so do `cc`, `ar` and `uname`, except that `measure`, `cc` and `ar` get
//! `TMPDIR` naming the lane's `tmp`; every other start of the install script
//! or of the lane script takes the lane's environment through [`Lane::run`] or
//! [`Lane::run_within`]. The cases need `cc`, `ar`, `readelf`, `nproc` and `find` on `PATH`, and each
//! record's target line names the machine `uname -m` prints. The patch cases are the apply case,
//! the listing case, the renamed-checkout case, the module case, the exchange case, the FIFO case
//! and the attribute case. They also need `git`, `cp` and `install` on `PATH`, the
//! renamed-checkout case and the exchange case `mv`, and the FIFO case `mkfifo`: each starts the
//! host's `git` on a scratch repository. The module case gives `build` a home of its own and
//! reads the test process's `HOME` for the toolchain where `RUSTUP_HOME` or `CARGO_HOME` is unset.
//! The lineage case also needs the
//! pinned toolchain, with which the checkout's launcher builds the tool `lane-read` that the
//! lane's `preflight` starts, and so do the build case and the patch cases, whose
//! `install.sh build` starts the tool `native-install` through that launcher. In the lineage,
//! build, patch and record cases
//! [`stand_in_pkg_config`] panics unless the install path is a shell word of ASCII letters, ASCII
//! digits and `_@%+=:,./-`, because the stand-in `pkg-config` prints that path bare, and the reader
//! of `crates/kestrike-tools/src/tools/native_install/reader.rs`, through which both
//! scripts ask, ends a word at a space
//! and refuses any other white space. A start of the digest script takes the lane's
//! environment as well. The cases over relocatable installs hold each install's path to the same
//! rule in [`shown`], and their flags name the core `-march=native`, which the digest script
//! hands to the host's `cc -M`. The patch cases also panic unless the lane's path, as
//! spelled and as resolved, holds only the bytes of [`LISTED`]: the build refuses another prefix
//! ahead of its apply, and no patch case that builds to a record passes with no patch applied.
//! The case of `record`'s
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
use std::time::{Duration, Instant};

use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::native_install::cleared::KEPT;
use kestrike_tools::tools::native_install::prefix::LISTED;
use regex::Regex;

use crate::fis_support::absent;
use crate::pre_push_checks::push::{Run, directory, top};
use crate::restart::{bounded, executable, shell_word};
use crate::rust_lane::{ASKED_OVER, LIMIT, Lane, asked_over, own_path};
use crate::scratch_support::executable_on;

/// The digest the scratch crate's `native/header-digest.sh` prints for every install.
const HEADER_DIGEST: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// The limit of a lane run. [`LIMIT`] bounds each start of the install script, `cc`, `ar` and
/// `uname`.
const PREFLIGHT: Duration = Duration::from_secs(120);

/// The longest a start of the install script takes to refuse a FIFO under a patch's name, below
/// [`LIMIT`], which ends a start that waits on the entry.
const FIFO_LIMIT: Duration = Duration::from_secs(20);

const INSTALL: &str = "crates/spdk-sys/native/install.sh";
const DIGEST: &str = "crates/spdk-sys/native/header-digest.sh";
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
    format!(
        "Target: {machine}-unknown-linux-gnu. {FLAGS}\nHeader digest: {digest}\nOutput: 0123456789abcdef\n"
    )
}

fn stub_record(krate: &Path, machine: &str) -> PathBuf {
    krate.join(format!(
        "src/generated/installs/{machine}-unknown-linux-gnu-stub"
    ))
}

/// `measured` runs `bash <script> measure` over `install` into `lane.dir()`, in the
/// test process's environment without `BASH_ENV`, with `env` and `TMPDIR` naming
/// `lane.path("tmp")` laid over it, under [`LIMIT`].
fn measured(lane: &Lane, install: &Path, script: &Path, env: &[(&str, &str)]) -> Run {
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

/// `lineage_of` runs [`measured`] over `install` in the test process's environment with `TMPDIR`
/// naming `lane.path("tmp")`, panics unless `measure` exits 0, and returns its standard output.
fn lineage_of(lane: &Lane, install: &Path, script: &Path) -> String {
    let step = measured(lane, install, script, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    step.stdout
}

fn stand_in_install(lane: &Lane, install: &Path, archives: &[&str]) {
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
/// `lane.path("install")` where `PKG_CONFIG_LIBDIR` names the directory [`asked_over`] wrote
/// beside it, the lane's own `SPDK_PKG_CONFIG_PATH` until a case names another, and exiting 1
/// elsewhere. It panics unless that path is a shell word that needs no quoting, since the stand-in
/// prints it bare.
fn stand_in_pkg_config(lane: &Lane) {
    let install = lane.path("install");
    shown(&install);
    let root = install.join("include");
    let lib = install.join("lib");
    let stub = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "{guard}",
            "case \" $* \" in\n",
            "  *' --variable=includedir spdk_nvme '*) ;;\n",
            "  *' --variable=includedir libdpdk '*) echo {root} ;;\n",
            "  *' --variable=libdir '*) echo {lib} ;;\n",
            "  *' --cflags '*) echo '-I{root} -include rte_config.h -march=stub -mrtm ' ;;\n",
            "  *' --static --libs libdpdk '*) echo '-L{install}/lib -Wl,--whole-archive ",
            "-l:librte_eal.a -Wl,--no-whole-archive -lm' ;;\n",
            "  *) echo 25.03.0 ;;\nesac\n",
        ),
        guard = ASKED_OVER,
        root = root.display(),
        lib = lib.display(),
        install = install.display(),
    );
    executable(&lane.bin().join("pkg-config"), &stub);
    asked_over(lane, &lane.path("pkgconfig"));
}

/// `bare_crate` makes the scratch crate `crates/spdk-sys` of the lane: a copy of the checkout's
/// install script, a link to the checkout's launcher and an empty `src/generated/installs`. Its
/// caller puts `native/header-digest.sh` in place.
fn bare_crate(lane: &Lane) -> PathBuf {
    let krate = lane.path("crates/spdk-sys");
    made(&krate.join("native/patches"));
    copied(&top().join(INSTALL), &krate.join("native/install.sh"));
    made(&lane.path("scripts"));
    linked(
        &top().join("scripts/tool.sh"),
        &lane.path("scripts/tool.sh"),
    );
    made(&krate.join("src/generated/installs"));
    krate
}

/// `scratch_crate` is [`scratch_crate_under`] for the lane's directory: [`bare_crate`] with an
/// empty `native/patches` and a stand-in digest script that prints [`HEADER_DIGEST`] for every
/// install.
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

fn set_digest<T: AsRef<str>>(patches: &[(&str, T)]) -> String {
    let line = |(name, contents): &(&str, T)| {
        let digest = hexdigest(contents.as_ref().as_bytes());
        format!("{digest}  patches/{name}\n")
    };
    let listing: String = patches.iter().map(line).collect();
    hexdigest(listing.as_bytes())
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
/// holds a copy of the checkout's lane script, links to the checkout's test inventory,
/// `scripts/tool.sh` and install
/// script, one output directory, `native/patches/`, and one install record `stub`: the target
/// line of `machine` with [`FLAGS`], the `Header digest:` line, the `Output:` line of that
/// directory's name, then `lineage`. Where
/// `patches` is `Some`, `native/patches/` holds each of its files by name and text, as
/// `0001-fix.patch` and `0002-fix.patch` of [`PATCH_SET`]; otherwise it is a link to the
/// checkout's `crates/spdk-sys/native/patches`. The lane's `GITHUB_OUTPUT` names
/// `github-output` in the scratch directory. Under `STUB_EXIT=0` the stand-in Cargo lists no
/// registry test, so a run whose lineage check passes exits 1 and writes `failure.txt`.
/// `preflight_in` returns the run, the record and the evidence directory.
fn preflight_in(
    lane: &Lane,
    machine: &str,
    lineage: &str,
    patches: Option<&[(&str, &str)]>,
) -> (Run, PathBuf, PathBuf) {
    preflight_under(lane, machine, lineage, patches, &[])
}

fn preflight_under(
    lane: &Lane,
    machine: &str,
    lineage: &str,
    patches: Option<&[(&str, &str)]>,
    pins: &[(&str, Option<&str>)],
) -> (Run, PathBuf, PathBuf) {
    let (root, record, evidence) = preflight_tree(lane, machine, lineage, patches);
    (preflight_run(lane, &root, pins), record, evidence)
}

/// `preflight_tree` makes the scratch root of [`preflight_in`] with its one install record and
/// returns the root, the record and the evidence directory.
fn preflight_tree(
    lane: &Lane,
    machine: &str,
    lineage: &str,
    patches: Option<&[(&str, &str)]>,
) -> (PathBuf, PathBuf, PathBuf) {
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
    made(&generated.join("outputs/0123456789abcdef"));
    made(&generated.join("installs"));
    let record = generated.join("installs/stub");
    let head = record_head(machine, &"1".repeat(64));
    written(&record, format!("{head}{lineage}"));
    (root, record, evidence)
}

/// `preflight_run` starts the lane's `preflight` in the scratch root `root` of [`preflight_tree`]
/// under `pins`.
fn preflight_run(lane: &Lane, root: &Path, pins: &[(&str, Option<&str>)]) -> Run {
    // The lane asks over its own `SPDK_PKG_CONFIG_PATH`, also behind a build that asked over the
    // install's metadata directory.
    asked_over(lane, &lane.path("pkgconfig"));
    let mut command = lane.lane(root, Path::new(SCRIPT), &["preflight"]);
    command
        .env("STUB_EXIT", "0")
        .env("STUB_ENV_DUMP", lane.path("cargo-env"))
        .env("GITHUB_OUTPUT", lane.path("github-output"));
    for (name, value) in pins {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    lane.run_within(command, PREFLIGHT)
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

/// The `Patches` line completes the record lineage after the pinned `Source` line.
fn inputs_of(measurement: &str) -> String {
    let lines = measurement.lines();
    let inputs = lines.filter(|line| line.starts_with("Patches: "));
    inputs.map(|line| format!("{line}\n")).collect()
}

/// `rebuilt` changes the archive digest while preserving the install's lineage.
fn rebuilt(lane: &Lane, archive: &Path) {
    let (source, object) = (lane.path("y.c"), lane.path("y.o"));
    written(&source, "int y;\n");
    compiled(lane, &source, &object);
    let words = [OsStr::new("rcs"), archive.as_os_str(), object.as_os_str()];
    ran("ar", &words, Some(&lane.path("tmp")));
}

/// The lane exports `measurement`'s `Archive: ` rows as `SPDK_SYS_ARCHIVE_ROWS` and their digest
/// as `SPDK_SYS_ARCHIVES`.
fn linked_rows(measurement: &str) -> String {
    let rows = measurement
        .lines()
        .filter(|line| line.starts_with("Archive: "));
    let rows: String = rows.map(|row| format!("{row}\n")).collect();
    assert!(!rows.is_empty(), "{measurement}");
    rows
}

struct Measured {
    lane: Lane,
    machine: String,
    measure: String,
    lineage: String,
}

fn measured_install(archives: &[&str]) -> Measured {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, archives);
    stand_in_pkg_config(&lane);
    recorded_inputs(&install);
    let measure = lineage_of(&lane, &install, &top().join(INSTALL));
    let (spdk, dpdk) = (pin(&lane, "SPDK_COMMIT"), pin(&lane, "DPDK_COMMIT"));
    let lineage = format!("Source: SPDK {spdk} DPDK {dpdk}\n{}", inputs_of(&measure));
    Measured {
        lane,
        machine: machine(),
        measure,
        lineage,
    }
}

const ONE_BUILD: &str =
    "holds a Build inputs, Compilers, Configure or Archive line, which measures one build";

#[test]
fn preflight_binds_the_record_lineage_and_refuses_one_the_install_does_not_measure() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    stand_in_pkg_config(&lane);
    recorded_inputs(&install);
    let machine = machine();
    let (step, _, evidence) = preflight_in(&lane, &machine, "", None);
    let native = kept(&evidence.join("native.txt"), &step, "unrecorded");
    let unrecorded = "- install record lineage unrecorded";
    assert!(native.contains(unrecorded), "{native}{}", step.stderr);
    let summary = lane.read("summary.md");
    let line = "- install record crates/spdk-sys/src/generated/installs/stub lineage unrecorded";
    assert!(summary.contains(line), "{summary}");
    let measure = lineage_of(&lane, &install, &top().join(INSTALL));
    let spdk = pin(&lane, "SPDK_COMMIT");
    let dpdk = pin(&lane, "DPDK_COMMIT");
    let lineage = format!("Source: SPDK {spdk} DPDK {dpdk}\n{}", inputs_of(&measure));
    let inputs = bytes(&install.join("share/spdk-sys/build-inputs.txt"));
    let line = format!("Build inputs: {}\n", hexdigest(&inputs));
    assert!(measure.contains(&line), "{measure}");
    let held = lineage.lines().zip(["Source: ", "Patches: "]);
    let held: Vec<bool> = held
        .map(|(line, prefix)| line.starts_with(prefix))
        .collect();
    assert_eq!(
        (lineage.lines().count(), held),
        (2, vec![true, true]),
        "{lineage}"
    );
    let (step, record, evidence) = preflight_in(&lane, &machine, &lineage, None);
    let failure = kept(&evidence.join("failure.txt"), &step, "matching");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let digest = hexdigest(&bytes(&record));
    let native = kept(&evidence.join("native.txt"), &step, "matching");
    let line = format!("- install record lineage {digest}");
    assert!(native.contains(&line), "{native}");
    let archives = hexdigest(&bytes(&evidence.join("native-archives.txt")));
    rebuilt(&lane, &lane.path("install/lib/librte_eal.a"));
    let (step, _, evidence) = preflight_in(&lane, &machine, &lineage, None);
    let failure = kept(&evidence.join("failure.txt"), &step, "rebuilt");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let native = kept(&evidence.join("native.txt"), &step, "rebuilt");
    assert!(native.contains(&line), "{native}");
    let other = hexdigest(&bytes(&evidence.join("native-archives.txt")));
    assert_ne!(other, archives, "the rebuilt archive hashes as the first");
    removed(&lane.path("install/share"));
    let (step, _, evidence) = preflight_in(&lane, &machine, &lineage, None);
    let failure = kept(&evidence.join("failure.txt"), &step, "built by hand");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let native = kept(&evidence.join("native.txt"), &step, "built by hand");
    assert!(native.contains(&line), "{native}");
    let measured = |prefix: &str| {
        let found = measure.lines().find(|line| line.starts_with(prefix));
        format!(
            "{lineage}{}\n",
            found.expect("the measurement holds the line")
        )
    };
    let stale = "records a lineage this install does not measure";
    let rows = [
        (
            "a source commit",
            lineage.replace(&spdk, &"0".repeat(40)),
            None,
            stale,
        ),
        (
            "a build inputs line",
            measured("Build inputs: "),
            None,
            ONE_BUILD,
        ),
        (
            "the patch set",
            lineage.clone(),
            Some(&PATCH_SET[..]),
            stale,
        ),
        (
            "a repeated patches line",
            format!("{lineage}{}", inputs_of(&measure)),
            None,
            stale,
        ),
        ("a compilers line", measured("Compilers: "), None, ONE_BUILD),
        ("a configure line", measured("Configure: "), None, ONE_BUILD),
        ("an archive line", measured("Archive: "), None, ONE_BUILD),
    ];
    let patches = format!("Patches: {}", set_digest(&PATCH_SET[..]));
    for (row, text, patch, refusal) in rows {
        let (step, _, evidence) = preflight_in(&lane, &machine, &text, patch);
        assert_eq!(step.code, Some(1), "{row}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step, row);
        assert!(failure.contains(refusal), "{row}: {failure}");
        if patch.is_some() {
            let measured = kept(&evidence.join("native-lineage.txt"), &step, row);
            let line = measured.lines().find(|line| line.starts_with("Patches: "));
            assert_eq!(line, Some(patches.as_str()), "{row}: {measured}");
        }
    }
}

#[test]
fn preflight_gives_cargo_the_digest_of_every_archive_row_a_bundled_archive_s_among_them() {
    let set = measured_install(&[ARCHIVES[0], ARCHIVES[1], "libisal.a"]);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let exported = |row: &str, rows: &str| {
        let (step, _, evidence) = preflight_in(lane, machine, lineage, None);
        let failure = kept(&evidence.join("failure.txt"), &step, row);
        assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
        let started = read(&lane.path("cargo-env"));
        let linked = hexdigest(rows.as_bytes());
        let exported = format!("SPDK_SYS_ARCHIVES={linked}\n");
        assert!(
            started.contains(&exported),
            "{row}: the lane's cargo starts without the digest {linked} of the measured Archive \
             rows: {started}"
        );
        let exported = format!("SPDK_SYS_ARCHIVE_ROWS={rows}");
        assert!(
            started.contains(&exported),
            "{row}: the lane's cargo starts without the measured Archive rows in \
             SPDK_SYS_ARCHIVE_ROWS"
        );
        assert_eq!(
            rows.as_bytes(),
            bytes(&evidence.join("native-archive-rows.txt")),
            "{row}: the exported rows are the bytes of native-archive-rows.txt"
        );
        hexdigest(&bytes(&evidence.join("native-archives.txt")))
    };
    let linked = linked_rows(&set.measure);
    let archives = exported("as measured", &linked);
    let install = lane.path("install");
    rebuilt(lane, &install.join("lib/libisal.a"));
    let bundled = linked_rows(&lineage_of(lane, &install, &top().join(INSTALL)));
    assert_ne!(bundled, linked, "the rebuilt libisal.a hashes as the first");
    let listed = exported("a rebuilt bundled archive", &bundled);
    assert_eq!(listed, archives, "native-archives.txt lists libisal.a");
    rebuilt(lane, &install.join("lib/librte_eal.a"));
    let relinked = linked_rows(&lineage_of(lane, &install, &top().join(INSTALL)));
    assert_ne!(
        relinked, bundled,
        "the rebuilt librte_eal.a hashes as before"
    );
    let listed = exported("a rebuilt DPDK archive", &relinked);
    assert_ne!(
        listed, archives,
        "native-archives.txt lists no librte_eal.a"
    );
}

#[test]
fn preflight_starts_a_record_s_line_behind_a_lone_carriage_return() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let inputs = set
        .measure
        .lines()
        .find(|line| line.starts_with("Build inputs: "));
    let inputs = inputs.expect("the measurement holds its build inputs");
    let behind = format!("{lineage}Note: n\r{inputs}\n");
    let (step, _, evidence) = preflight_in(lane, machine, &behind, None);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = kept(&evidence.join("failure.txt"), &step, "a measurement field");
    assert!(failure.contains(ONE_BUILD), "{failure}");
    let behind = lineage.replacen("Patches: ", "Note: n\rPatches: ", 1);
    assert_ne!(&behind, lineage, "{lineage}");
    let (step, record, evidence) = preflight_in(lane, machine, &behind, None);
    let failure = kept(&evidence.join("failure.txt"), &step, "a lineage field");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let native = kept(&evidence.join("native.txt"), &step, "a lineage field");
    let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
    assert!(native.contains(&line), "{native}");
}

/// The qualified envelope's reader takes a record's target and header digest from lines that a
/// carriage return ends as well, where the crate's build and the word `target-line` read the
/// lines that a line feed ends. A record with a note, a carriage return that no line feed
/// follows and a `Header digest: ` of other digits, ahead of its own lines, is the record's own
/// digest to the build and those other digits to the envelope. The lane ends at such a record,
/// for a `Target: `, a `Header digest: ` and an `Output: ` field there, under line feeds and
/// under carriage returns and line feeds, and names no lineage: a lane that read on wrote
/// `native.txt` and went on to the envelope.
#[test]
fn preflight_refuses_a_record_with_a_field_the_build_reads_behind_a_lone_carriage_return() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let fields = [
        format!("Target: {machine}-unknown-linux-gnu. Flags: -I/other/include -Inative"),
        format!("Header digest: {}", "2".repeat(64)),
        "Output: fedcba9876543210".to_owned(),
    ];
    for field in &fields {
        for end in ["\n", "\r\n"] {
            let row = format!("{field:?} under {end:?}");
            let (root, record, evidence) = preflight_tree(lane, machine, lineage, None);
            let own = String::from_utf8(bytes(&record)).expect("the record is text");
            written(
                &record,
                format!("Note: n\r{field}\n{own}").replace('\n', end),
            );
            let step = preflight_run(lane, &root, &[]);
            assert_eq!(step.code, Some(1), "{row}: {}", step.stderr);
            let failure = kept(&evidence.join("failure.txt"), &step, &row);
            let reason = "holds a Target, Header digest or Output field behind a carriage return \
                          that ends no line";
            assert!(failure.contains(reason), "{row}: {failure}{}", step.stderr);
            assert!(
                absent(&evidence.join("native.txt")),
                "{row}: the lane named the record's lineage"
            );
        }
    }
}

#[test]
fn preflight_refuses_a_record_that_holds_a_nul_byte() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let notes = "Note: n\n".repeat(16 * 1024);
    let rows = [
        (
            "a NUL in the Source line",
            lineage.replacen("Source: SPDK ", "Source: SPDK \0", 1),
        ),
        (
            "a NUL in the Patches line",
            lineage.replacen("Patches: ", "Patches: \0", 1),
        ),
        (
            "a NUL behind 128 KiB of notes",
            format!("{notes}Note: \0\n{lineage}"),
        ),
    ];
    for (row, text) in rows {
        assert_eq!(text.matches('\0').count(), 1, "{row}: {text:?}");
        let (step, record, evidence) = preflight_in(lane, machine, &text, None);
        assert_eq!(step.code, Some(1), "{row}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step, row);
        let named = record
            .strip_prefix(lane.path("root"))
            .expect("the record stands under the root");
        let reason = format!("{} holds a NUL byte", named.display());
        assert!(failure.contains(&reason), "{row}: {failure}");
        assert!(
            absent(&evidence.join("native.txt")),
            "{row}: the lane named the record's lineage"
        );
        let (step, record, evidence) = preflight_in(lane, machine, &text.replace('\0', ""), None);
        let native = kept(&evidence.join("native.txt"), &step, row);
        let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
        assert!(native.contains(&line), "{row}: {native}");
    }
}

/// The lane takes the target line of every record under `installs` from the tool's word
/// `target-line`: the crate's build reads them all and refuses every record for one whose
/// target line stands outside its form. A second record, of another machine, whose flags a tab
/// parts ends the lane with the word's line, which names that record and the line, and the lane
/// names no lineage. With single spaces in that record the lane goes on and names the lineage
/// of the record its install selects.
#[test]
fn preflight_ends_at_a_record_whose_target_line_is_outside_the_form_the_build_reads() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    for (flags, read) in [
        ("-I/a/include\t-Inative", false),
        ("-I/a/include -Inative", true),
    ] {
        let (root, record, evidence) = preflight_tree(lane, machine, lineage, None);
        let other = record.with_file_name("other");
        let text = format!(
            "Target: other-unknown-linux-gnu. Flags: {flags}\nHeader digest: 1\nOutput: \
             0123456789abcdef\n"
        );
        written(&other, text);
        let step = preflight_run(lane, &root, &[]);
        assert_eq!(step.code, Some(1), "{flags:?}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step, flags);
        let refusal = "an install record's target line: native-install: \
                       crates/spdk-sys/src/generated/installs/other holds the target line \
                       `Target: other-unknown-linux-gnu. Flags: -I/a/include\\t-Inative`";
        assert_eq!(failure.contains(refusal), !read, "{flags:?}: {failure}");
        if read {
            let native = kept(&evidence.join("native.txt"), &step, flags);
            let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
            assert!(native.contains(&line), "{flags:?}: {native}");
        } else {
            assert!(
                absent(&evidence.join("native.txt")),
                "{flags:?}: the lane named the record's lineage"
            );
        }
    }
}

/// The lane reads the record its install selects as the crate's build reads it where a carriage
/// return and a line feed end each of the record's lines: the word `target-line` gives the
/// target line without the carriage return, and the lane takes the output's name without it as
/// well. A lane that kept the byte looked for an output directory whose name ends in it and
/// ended there, for a record the build reads. The lane names the record's lineage and the
/// output of the record's name. The same record with an empty `Output: ` line, which the build
/// refuses for a name that is no 16 lowercase hexadecimal digits, ends the lane with the name
/// and that form: without the carriage return the name is empty, and a lane that tested only
/// whether the named directory stands found the outputs directory itself and named it.
#[test]
fn preflight_reads_a_record_whose_lines_a_carriage_return_and_a_line_feed_end() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let (root, record, evidence) = preflight_tree(lane, machine, lineage, None);
    let returned = String::from_utf8(bytes(&record)).expect("the record is text");
    let returned = returned.replace('\n', "\r\n");
    written(&record, &returned);
    let step = preflight_run(lane, &root, &[]);
    let row = "a record of CRLF line ends";
    let failure = kept(&evidence.join("failure.txt"), &step, row);
    assert!(
        !failure.contains("names the output"),
        "{failure}{}",
        step.stderr
    );
    let native = kept(&evidence.join("native.txt"), &step, row);
    let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
    assert!(native.contains(&line), "{native}");
    let output = " with generated crates/spdk-sys/src/generated/outputs/0123456789abcdef for `";
    assert!(native.contains(output), "{native}");
    let (root, record, evidence) = preflight_tree(lane, machine, lineage, None);
    let unnamed = returned.replacen("Output: 0123456789abcdef\r\n", "Output: \r\n", 1);
    assert_ne!(unnamed, returned);
    written(&record, unnamed);
    let step = preflight_run(lane, &root, &[]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let row = "an empty output name of CRLF line ends";
    let failure = kept(&evidence.join("failure.txt"), &step, row);
    let reason = "names the output ``, which is no 16 lowercase hexadecimal digits";
    assert!(failure.contains(reason), "{failure}{}", step.stderr);
    assert!(
        absent(&evidence.join("native.txt")),
        "the lane named the outputs directory itself"
    );
}

/// `native_identity` joins its install's flags into the line it selects a record by, under an
/// `IFS` of its own. Under a start-up file that sets `IFS` to a comma, a lane that joined by
/// that value compared a line whose flags commas join, and selected a record of that line,
/// which the crate's build matches with no install, and named its lineage. The lane selects no
/// record for that one and names no lineage, and under the same file it selects the record
/// whose flags single spaces part.
#[test]
fn preflight_joins_its_install_s_flags_under_an_ifs_of_its_own() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let startup = lane.path("startup.sh");
    written(&startup, "IFS=,\n");
    let startup = startup.to_str().expect("the scratch path is UTF-8");
    let pins = [("BASH_ENV", Some(startup))];
    let (root, record, evidence) = preflight_tree(lane, machine, lineage, None);
    let own = String::from_utf8(bytes(&record)).expect("the record is text");
    let (target, rest) = own.split_once('\n').expect("the record holds lines");
    let (ahead, flags) = target.split_once("Flags: ").expect("the line holds flags");
    let flags = flags.strip_suffix(" -Inative").expect("the flags end");
    let joined = flags.replace(' ', ",");
    written(&record, format!("{ahead}Flags: {joined} -Inative\n{rest}"));
    let step = preflight_run(lane, &root, &pins);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let row = "a record whose flags commas join";
    let failure = kept(&evidence.join("failure.txt"), &step, row);
    assert!(
        failure.contains("0 install records name `"),
        "{failure}{}",
        step.stderr
    );
    assert!(
        absent(&evidence.join("native.txt")),
        "the lane named the lineage of a record the build matches with no install"
    );
    let (step, record, evidence) = preflight_under(lane, machine, lineage, None, &pins);
    let native = kept(
        &evidence.join("native.txt"),
        &step,
        "a record of single spaces",
    );
    let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
    assert!(native.contains(&line), "{native}");
}

#[test]
fn preflight_ends_at_a_count_of_the_record_s_nul_bytes_that_fails() {
    let set = measured_install(&ARCHIVES);
    let failing = concat!(
        "#!/usr/bin/env bash\nPATH=${PATH#*:}\n",
        "case \"$*\" in '-cd \\0') exit 2 ;; esac\nexec tr \"$@\"\n",
    );
    executable(&set.lane.bin().join("tr"), failing);
    let (step, record, evidence) = preflight_in(&set.lane, &set.machine, &set.lineage, None);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = kept(&evidence.join("failure.txt"), &step, "a failed count");
    let named = record
        .strip_prefix(set.lane.path("root"))
        .expect("the record stands under the root");
    let reason = format!("reading {} failed", named.display());
    assert!(failure.contains(&reason), "{failure}");
    assert!(
        absent(&evidence.join("native.txt")),
        "the lane named the record's lineage"
    );
}

#[test]
fn preflight_refuses_a_metadata_path_with_an_entry_that_is_no_absolute_path() {
    let set = measured_install(&ARCHIVES);
    let (lane, machine, lineage) = (&set.lane, &set.machine, &set.lineage);
    let absolute = lane.path("pkgconfig");
    let absolute = absolute.to_str().expect("the scratch path is UTF-8");
    for value in [
        Some("pkgconfig".to_owned()),
        Some(format!("{absolute}:pkgconfig")),
        Some(format!("{absolute}:")),
        Some(String::new()),
        None,
    ] {
        let metadata = [("SPDK_PKG_CONFIG_PATH", value.as_deref())];
        let (step, _, evidence) = preflight_under(lane, machine, lineage, None, &metadata);
        assert_eq!(step.code, Some(1), "{value:?}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step, &format!("{value:?}"));
        let reason = format!(
            "SPDK_PKG_CONFIG_PATH is `{}`; each of its entries must be an absolute path",
            value.as_deref().unwrap_or_default()
        );
        assert!(failure.contains(&reason), "{value:?}: {failure}");
        assert!(
            absent(&evidence.join("pkg-config.txt")),
            "{value:?}: the lane started pkg-config"
        );
    }
}

#[test]
fn preflight_ends_at_a_read_of_the_record_s_lineage_that_fails() {
    let set = measured_install(&ARCHIVES);
    let failing = concat!(
        "#!/usr/bin/env bash\nPATH=${PATH#*:}\n",
        "case \"$*\" in *'(Source|Patches): '*) exit 2 ;; esac\nexec grep \"$@\"\n",
    );
    executable(&set.lane.bin().join("grep"), failing);
    let (step, record, evidence) = preflight_in(&set.lane, &set.machine, &set.lineage, None);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = kept(&evidence.join("failure.txt"), &step, "a failed read");
    let named = record
        .strip_prefix(set.lane.path("root"))
        .expect("the record stands under the root");
    let reason = format!("reading {} failed", named.display());
    assert!(failure.contains(&reason), "{failure}");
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
            "[ \"$3\" != apply ] || {{ patch=${{!#}}; ",
            "[ -z \"${{STUB_PATCH:-}}\" ] || echo changed >> \"$STUB_PATCH\"; ",
            "[ \"${{patch##*/}}\" != \"${{STUB_UNAPPLIED:-}}\" ] || ",
            "{{ echo 'patch does not apply' >&2; exit 1; }}; ",
            "(cd \"$2\" && cat \"$patch\") >> \"${{STUB_APPLIED:-/dev/null}}\"; exit; }}\n",
            "[ \"$3\" != rev-parse ] || {{ case \"$2\" in */dpdk) echo {dpdk} ;; ",
            "*) echo {spdk} ;; esac; }}\n",
        ),
        configure = shell_word(&file),
        dpdk = dpdk,
        spdk = spdk,
    );
    executable(&lane.bin().join("git"), &git);
    executable(&lane.bin().join("make"), make);
    host_program_stand_ins(lane);
    (spdk, dpdk)
}

/// `host_program_stand_ins` writes into the lane's `bin/` the programs whose version `build` reads
/// ahead of its clone, and a package query `rpm` that answers every package as installed: `build`
/// then tells the module of its DPDK build present on a host that holds none.
fn host_program_stand_ins(lane: &Lane) {
    for program in ["meson", "ninja", "autoreconf", "nasm"] {
        let version = format!("#!/bin/sh\necho 'stub {program} 1.0'\n");
        executable(&lane.bin().join(program), &version);
    }
    executable(&lane.bin().join("rpm"), "#!/bin/sh\nexit 0\n");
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

const FAILING_MKTEMP: &str = concat!(
    "#!/usr/bin/env bash\n",
    "if [ -d \"$STUB_PREFIX/lib\" ]; then\n",
    "  echo call >> \"$STUB_COUNT\"\n",
    "  [ \"$(wc -l < \"$STUB_COUNT\")\" -ne \"$STUB_FAILS\" ] || ",
    "{ echo 'mktemp: the stand-in makes no entry' >&2; exit 1; }\n",
    "fi\n",
    "PATH=${PATH#*:} exec mktemp \"$@\"\n",
);

const CUT_CAT: &str = concat!(
    "#!/usr/bin/env bash\nPATH=${PATH#*:}\n",
    "case ${1-} in */build.txt | */record) head -c 20 -- \"$1\"; exit 1 ;; esac\n",
    "exec cat \"$@\"\n",
);

fn stand_in(lane: &Lane, name: &str, program: &str, script: &str, behind: &[PathBuf]) -> OsString {
    let directory = lane.path(name);
    made(&directory);
    executable(&directory.join(program), script);
    let own = own_path();
    let ahead = std::iter::once(directory).chain(behind.iter().cloned());
    std::env::join_paths(ahead.chain(std::env::split_paths(&own))).expect("no entry holds a colon")
}

struct Rig {
    krate: PathBuf,
    record: PathBuf,
    install: PathBuf,
    staged: PathBuf,
    resolved: PathBuf,
    used: PathBuf,
    scratch: PathBuf,
    spdk: String,
    dpdk: String,
    machine: String,
}

impl Rig {
    fn new(lane: &Lane) -> Self {
        let install = lane.path("install");
        stand_in_install(lane, &install, &ARCHIVES);
        stand_in_pkg_config(lane);
        let staged = lane.path("staged");
        // `install.sh build` takes a prefix that is absent or empty; the stand-in `make install` copies
        // the staged files into it.
        fs::rename(&install, &staged)
            .unwrap_or_else(|error| panic!("{}: {error}", staged.display()));
        let (spdk, dpdk) = build_stand_ins(lane, CONFIGURE, MAKE);
        let krate = scratch_crate(lane);
        let machine = machine();
        let record = stub_record(&krate, &machine);
        written(&record, record_head(&machine, HEADER_DIGEST));
        let scratch = lane.path("build-tmp");
        made(&scratch);
        let resolved = fs::canonicalize(lane.dir())
            .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()))
            .join("install");
        let used = if plain(&install) {
            install.clone()
        } else {
            resolved.clone()
        };
        Self {
            krate,
            record,
            install,
            staged,
            resolved,
            used,
            scratch,
            spdk,
            dpdk,
            machine,
        }
    }

    fn started(&self, lane: &Lane, mut command: Command, env: &[(&str, &OsStr)]) -> Run {
        asked_over(lane, &self.used.join("lib/pkgconfig"));
        command
            .arg(&self.install)
            .arg("--target-arch=stub")
            .env("TMPDIR", &self.scratch)
            .env("STUB_PREFIX", &self.install)
            .envs(env.iter().copied());
        lane.run(command)
    }

    fn build(&self, lane: &Lane, env: &[(&str, &OsStr)]) -> Run {
        let mut command = lane.command("bash");
        command
            .arg(self.krate.join("native/install.sh"))
            .arg("build");
        self.started(lane, command, env)
    }

    fn build_on(&self, lane: &Lane, register: &Path) -> Run {
        let mut command = lane.command("bash");
        let bound = r#"source "$0" normalize && MIDR_EL1=$1 && shift && build "$@""#;
        command
            .args(["-c", bound])
            .arg(self.krate.join("native/install.sh"))
            .arg(register);
        self.started(lane, command, &[])
    }

    fn listed(&self) -> bool {
        in_list(&self.install) && in_list(&self.resolved)
    }

    fn refused_for_its_path(&self, lane: &Lane) -> bool {
        if self.listed() {
            return false;
        }
        let step = self.build(lane, &[]);
        assert_eq!(step.code, Some(1), "{}", step.stderr);
        let reason = " holds the byte `";
        assert!(step.stderr.contains(reason), "{}", step.stderr);
        true
    }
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
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    stand_in_pkg_config(&lane);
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
        asked_over(&lane, &used.join("lib/pkgconfig"));
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
            .arg("--target-arch=stub")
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
    assert!(!recorded.contains("Build inputs: "), "{recorded}");
    let listing = format!("{}  patches/0001-fix.patch\n", hexdigest(PATCH.as_bytes()));
    let patches = format!("Patches: {}\n", hexdigest(listing.as_bytes()));
    assert!(recorded.contains(&patches), "{recorded}");
    let built = read(&install.join("share/spdk-sys/build.txt"));
    assert!(built.contains(&digest), "{built}");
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
/// no Git variable of the test process and an empty configuration, under `LC_ALL=C`, and returns
/// the run. The lane's environment keeps the test process's locale, and a case reads Git's
/// refusal in English.
fn host_git(lane: &Lane, git: &Path, tree: &Path, words: &[&OsStr]) -> Run {
    let mut command = lane.command(git);
    let identity = ["user.name=case", "user.email=case@example.invalid"];
    crate::git_support::unmaintained(&mut command)
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(tree);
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
        stand_in_install(lane, &lane.path("install"), &ARCHIVES);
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
        host_program_stand_ins(lane);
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
        let mut command = self.lane.command("bash");
        command.arg(INSTALL).arg("build");
        self.built(root, command, env)
    }

    /// `build_over` is [`Patched::build`] on a host whose system directories of a Python's
    /// packages are `roots` alone: the shell reads the script, sets its `MODULE_ROOTS` and calls
    /// its `build`.
    fn build_over(&self, root: &Path, roots: &Path, env: &[(&str, &OsStr)]) -> Run {
        let mut command = self.lane.command("bash");
        let bound = r#"source "$0" normalize && MODULE_ROOTS=("$1") && shift && build "$@""#;
        command.args(["-c", bound, INSTALL]).arg(roots);
        self.built(root, command, env)
    }

    fn built(&self, root: &Path, mut command: Command, env: &[(&str, &OsStr)]) -> Run {
        let used = if plain(&self.install) {
            &self.install
        } else {
            &self.resolved
        };
        asked_over(self.lane, &used.join("lib/pkgconfig"));
        command
            .current_dir(root)
            .arg(&self.install)
            .arg("--target-arch=stub")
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
    format!("Patches: {}\n", set_digest(patches))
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
        let unlisted = "native-install: native/patches cannot be listed: ";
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

/// `toolchain_homes` names the directories in which the test process's `rustup` and Cargo keep
/// their toolchains, so a `build` that a case gives a home of its own starts the launcher's
/// toolchain all the same. It reads `HOME` for a name the environment does not set.
fn toolchain_homes() -> [(&'static str, PathBuf); 2] {
    [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")].map(|(name, default)| {
        let set = std::env::var_os(name).filter(|value| !value.is_empty());
        let under_home = || {
            let home = std::env::var_os("HOME").expect("the test process has a HOME");
            PathBuf::from(home).join(default)
        };
        (name, set.map_or_else(under_home, PathBuf::from))
    })
}

/// How a row of the module case ends: refused ahead of the clone, at a clone the stand-in `git`
/// fails, or with a recorded install.
#[derive(Clone, Copy)]
enum End {
    Refused,
    Cloned,
    Built,
}

/// The words `build` gives `rpm` for the package that holds the module.
const RPM_WORDS: &str = "-q python3-pyelftools";

/// The words `build` gives `dpkg-query` for that package: the format prints the one word of the
/// package's state, `installed` for an installed one.
const DPKG_WORDS: &str = "-W -f ${db:Status-Status} python3-pyelftools";

/// `query` is a stand-in package query that runs `answer` where its words are `words` and exits
/// 2 on any other, which `build` reads as an answer that names no installed package.
fn query(words: &str, answer: &str) -> String {
    format!("#!/bin/sh\n[ \"$*\" = '{words}' ] || exit 2\n{answer}\n")
}

/// `build` tells ahead of its clone whether the host holds the module that DPDK's build imports
/// where a Python reads it with no variable set, by a file test below the home and the system's
/// directories and by two package queries. Each row gives `build` a home and a system directory
/// of its own and stand-ins of `rpm` and `dpkg-query`, which answer the words of [`RPM_WORDS`]
/// and [`DPKG_WORDS`] alone; a stand-in that exits 127 stands for a program the host does not
/// hold. Where a means answers and none tells the module present, `build` exits 1 with one line
/// of its own that names the module, its package and the directories read: it makes no clone,
/// the scratch directory holds no tree, no entry stands at the prefix and the record keeps its
/// bytes. The file test and each of the two queries tells absence alone: a directory of a
/// Python's packages that holds the module's directory without its initial file, an `rpm` that
/// names no installed package, and a `dpkg-query` that knows the package as not installed or
/// not at all. A query that answers `installed` only to a variable outside the fixed list tells
/// no module either, since `build` starts each query as it starts `configure`. Where the home's
/// per-user directory holds the module the build records its install, the end the outcome names
/// for such a home. Where a system directory holds it, where either query answers that the
/// package is installed beside a means that tells absence, and where no query starts and no
/// directory stands, the build reaches its clone.
#[test]
fn the_controlled_build_refuses_a_host_without_its_python_module_ahead_of_its_clone() {
    let lane = Lane::new();
    let marker = lane.path("cloned");
    let cloned = format!(
        ": > {} && [ -z \"${{STUB_CLONE_FAILS:-}}\" ]",
        shell_word(&marker)
    );
    let patched = Patched::new(&lane, &cloned);
    let machine = machine();
    let head = record_head(&machine, HEADER_DIGEST);
    let krate = scratch_crate(&lane);
    let record = stub_record(&krate, &machine);
    let own = [("0001-top.patch", one_line_patch("top.c", "one", "two"))];
    patch_set(&krate, &own);
    let no = query(RPM_WORDS, "echo \"package $2 is not installed\"\nexit 1");
    let yes = query(RPM_WORDS, "exit 0");
    let installed = query(DPKG_WORDS, "printf installed");
    let uninstalled = query(DPKG_WORDS, "printf not-installed");
    let unknown = query(DPKG_WORDS, "exit 1");
    let leaked = query(RPM_WORDS, "[ -n \"$STUB_OUTSIDE\" ]");
    let outside = query(DPKG_WORDS, "[ -z \"$STUB_OUTSIDE\" ] || printf installed");
    let missing = "#!/bin/sh\nexit 127\n";
    let site = ".local/lib/python3.9/site-packages";
    let user_module = format!("{site}/elftools/__init__.py");
    let user_directory = format!("{site}/elftools/");
    let system_module = "python3/dist-packages/elftools/__init__.py";
    // The row's name, its `rpm`, its `dpkg-query`, the entry under its home, the entry under
    // its system directory, and its end.
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, &str, &str, End); 11] = [
        ("rpm: not installed", &no, missing, "", "", End::Refused),
        ("a module directory without its file", missing, missing, &user_directory, "", End::Refused),
        ("rpm: installed to a dropped name", &leaked, missing, "", "", End::Refused),
        ("dpkg-query: not-installed", missing, &uninstalled, "", "", End::Refused),
        ("dpkg-query: no such package", missing, &unknown, "", "", End::Refused),
        ("dpkg-query: installed to a dropped name", missing, &outside, "", "", End::Refused),
        ("the module under the home", &no, &uninstalled, &user_module, "", End::Built),
        ("the module under a system directory", &no, &uninstalled, "", system_module, End::Cloned),
        ("rpm: installed", &yes, &uninstalled, "", "", End::Cloned),
        ("dpkg-query: installed", &no, &installed, "", "", End::Cloned),
        ("no means", missing, missing, "", "", End::Cloned),
    ];
    let none: Vec<OsString> = Vec::new();
    let homes = toolchain_homes();
    for (index, (name, rpm, dpkg, held, system, end)) in rows.into_iter().enumerate() {
        let home = lane.path(&format!("home-{index}"));
        let roots = lane.path(&format!("system-{index}"));
        for (base, entry) in [(&home, held), (&roots, system)] {
            let path = base.join(entry);
            if entry.ends_with("__init__.py") {
                made(
                    path.parent()
                        .expect("the module's file stands in its directory"),
                );
                written(&path, "");
            } else {
                made(&path);
            }
        }
        executable(&lane.bin().join("rpm"), rpm);
        executable(&lane.bin().join("dpkg-query"), dpkg);
        written(&record, &head);
        // `STUB_OUTSIDE` is a name outside the fixed list: a query that `build` starts as it
        // starts `configure` does not get it.
        let mut env = vec![
            ("HOME", home.as_os_str()),
            ("STUB_OUTSIDE", OsStr::new("1")),
        ];
        env.extend(homes.iter().map(|(name, path)| (*name, path.as_os_str())));
        if matches!(end, End::Cloned) {
            env.push(("STUB_CLONE_FAILS", OsStr::new("1")));
        }
        let step = patched.build_over(lane.dir(), &roots, &env);
        match end {
            End::Refused => {
                assert_eq!(step.code, Some(1), "{name}: {}", step.stderr);
                let own_lines = step.stderr.lines();
                let own_lines: Vec<&str> = own_lines
                    .filter(|line| line.starts_with("install.sh: "))
                    .collect();
                assert_eq!(own_lines.len(), 1, "{name}: {}", step.stderr);
                let user = home.join(".local/lib");
                for word in [
                    "the Python module elftools",
                    "no package python3-pyelftools is installed",
                    &user.display().to_string(),
                    &roots.display().to_string(),
                ] {
                    assert!(
                        own_lines[0].contains(word),
                        "{name}: {word}: {}",
                        step.stderr
                    );
                }
                assert!(
                    absent(&marker),
                    "{name}: the refused build started its clone"
                );
                assert_eq!(entries(&patched.scratch), none, "{name}: a scratch tree");
                assert!(absent(&patched.install), "{name}: an entry at the prefix");
                assert_eq!(read(&record), head, "{name}: the record changed");
            }
            End::Cloned => {
                assert!(!absent(&marker), "{name}: no clone: {}", step.stderr);
                assert_ne!(step.code, Some(0), "{name}: {}", step.stdout);
                fs::remove_file(&marker)
                    .unwrap_or_else(|error| panic!("{}: {error}", marker.display()));
            }
            End::Built => {
                assert_eq!(step.code, Some(0), "{name}: {}", step.stderr);
                let recorded = read(&record);
                assert!(recorded.contains(&patches_line(&own)), "{name}: {recorded}");
                removed(&patched.install);
                for file in [&marker, &patched.seen] {
                    fs::remove_file(file)
                        .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
                }
            }
        }
    }
    // Each row gives `build` a system directory of its own, so the script's list is read as
    // text: the directories a Python of either package family reads with no variable set, and
    // the environment of the pinned SPDK's dependency script.
    let roots = "MODULE_ROOTS=(/usr/lib /usr/lib64 /usr/local/lib /usr/local/lib64 \
                 /var/spdk/dependencies/pip/lib)";
    let listed = code_lines(INSTALL).iter().any(|line| line == roots);
    assert!(listed, "the install script holds no line {roots}");
}

/// The files the generator digest hashes, by their paths from the crate, in the order of its
/// listing.
const GENERATOR_FILES: [&str; 6] = [
    "regenerate.sh",
    "native/bindings.h",
    "native/shim.h",
    "native/layout_table.rs",
    "native/macro_closure.rs",
    "native/pattern.rs",
];

const GENERATOR_DIGEST: &str = "crates/spdk-sys/native/generator-digest.sh";

/// Two checkouts and the start-up file that exchanges them. Bash reads the file in the script's
/// own shell ahead of the script's first command: it renames `started` to `moved`, puts `decoy`
/// at the path of `started` and unsets `BASH_ENV`, so no shell the script starts repeats it.
struct Exchange {
    started: PathBuf,
    moved: PathBuf,
    decoy: PathBuf,
    startup: PathBuf,
}

impl Exchange {
    /// `new` makes the two checkouts under the lane's `name`. Each is a [`scratch_crate_under`]
    /// with a copy of `script`, where one is named, and the files the digest scripts read; the
    /// two differ in their one patch, in the header their `native/bindings.h` includes and in
    /// each other file of [`GENERATOR_FILES`], so each script prints another line in each. `new`
    /// returns the exchange and the patch set of `started`.
    fn new(lane: &Lane, name: &str, script: Option<&str>) -> (Self, [(&'static str, String); 1]) {
        let root = lane.path(name);
        let (started, decoy) = (root.join("started"), root.join("decoy"));
        let own = [("0001-top.patch", one_line_patch("top.c", "one", "two"))];
        let foreign = [("0001-top.patch", one_line_patch("top.c", "one", "other"))];
        for (checkout, patches, header) in [
            (&started, &own, "spdk/version.h"),
            (&decoy, &foreign, "spdk/config.h"),
        ] {
            let krate = scratch_crate_under(checkout);
            patch_set(&krate, patches);
            if let Some(script) = script {
                copied(&top().join(script), &checkout.join(script));
            }
            for file in GENERATOR_FILES {
                written(&krate.join(file), format!("#include <{header}>\n"));
            }
        }
        let moved = root.join("moved");
        let startup = root.join("exchange.sh");
        let text = format!(
            "mv {started} {moved} && mv {decoy} {started}\nunset BASH_ENV\n",
            started = shell_word(&started),
            moved = shell_word(&moved),
            decoy = shell_word(&decoy),
        );
        written(&startup, text);
        let exchange = Self {
            started,
            moved,
            decoy,
            startup,
        };
        (exchange, own)
    }

    fn env(&self) -> [(&'static str, &OsStr); 1] {
        [("BASH_ENV", self.startup.as_os_str())]
    }

    /// `made` panics unless the start-up file made the exchange: the started checkout stands at
    /// `moved` and the decoy at the path of `started`, so the row's script read the file.
    #[track_caller]
    fn made(&self, row: &str) {
        let exchanged = self.moved.is_dir() && self.started.is_dir();
        assert!(exchanged, "{row}: the start-up file exchanged no checkout");
    }
}

/// Each of the three scripts that work on the checkout they stand in, started by its relative
/// path from a checkout that a start-up file exchanges for another ahead of the script's first
/// command, works in the checkout it was started in. The file renames the started checkout and
/// puts a decoy at its path, where Bash keeps the path of its working directory as it read it
/// at its start: a logical `cd` forms the script's directory from that path and enters the
/// decoy. `measure` prints the `Patches` line of the started checkout's patch. `build`, under a
/// relative `TMPDIR` that names a directory of the started checkout alone, shows `configure`
/// that patch applied and writes the started checkout's record, and the decoy's record keeps
/// its bytes. The header digest, under a relative entry of `PATH` whose `cc` fails in the
/// decoy, is the one the case computes from the headers the started checkout's bindings
/// include, and the generator digest the one it computes from the started checkout's files.
#[test]
fn a_script_started_in_a_checkout_exchanged_ahead_of_its_first_command_works_in_the_started_one() {
    let lane = Lane::new();
    let patched = Patched::new(&lane, ":");
    let machine = machine();
    let head = record_head(&machine, HEADER_DIGEST);

    let (exchange, own) = Exchange::new(&lane, "measure", None);
    let step = patched.measure(&exchange.started, &exchange.env());
    exchange.made("measure");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let line = patches_line(&own);
    assert!(step.stdout.starts_with(&line), "{}", step.stdout);

    let (exchange, own) = Exchange::new(&lane, "build", None);
    let record_under = |root: &Path| stub_record(&root.join("crates/spdk-sys"), &machine);
    for root in [&exchange.started, &exchange.decoy] {
        written(&record_under(root), &head);
    }
    made(&exchange.started.join("scratch"));
    let [startup] = exchange.env();
    let step = patched.build(
        &exchange.started,
        &[startup, ("TMPDIR", OsStr::new("scratch"))],
    );
    exchange.made("build");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let seen = "top.c: two\ndpdk/sub.c: one\nindex of .: as cloned\nindex of dpdk: as cloned\n";
    assert_eq!(read(&patched.seen), seen, "{}", step.stderr);
    // The started checkout stands at `moved` and the decoy at the path of `started`.
    let recorded = read(&record_under(&exchange.moved));
    assert!(recorded.contains(&patches_line(&own)), "{recorded}");
    let decoy = read(&record_under(&exchange.started));
    assert_eq!(decoy, head, "the build wrote the decoy's record");

    let (exchange, _) = Exchange::new(&lane, "header-digest", Some(DIGEST));
    let root = patched.staged.join("include");
    written(
        &root.join("rte_config.h"),
        "#include <rte_build_config.h>\n",
    );
    // The started checkout's `tools/cc` is a link to the host's compiler, and the decoy's fails.
    let cc = executable_on("cc", &own_path());
    for checkout in [&exchange.started, &exchange.decoy] {
        made(&checkout.join("tools"));
    }
    linked(&cc, &exchange.started.join("tools/cc"));
    executable(&exchange.decoy.join("tools/cc"), "#!/bin/sh\nexit 1\n");
    let mut command = lane.command("bash");
    command
        .current_dir(&exchange.started)
        .arg(DIGEST)
        .arg(&root)
        .arg(format!("-I{}", root.display()))
        .args(RELOCATABLE_FLAGS.split(' '))
        .env("PATH", format!("tools:{}", pin(&lane, "PATH")))
        .envs(exchange.env());
    let step = lane.run(command);
    exchange.made("the header digest");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let digest = format!("{}\n", summed(&patched.staged, None));
    assert_eq!(step.stdout, digest, "{}", step.stderr);

    let (exchange, _) = Exchange::new(&lane, "generator-digest", Some(GENERATOR_DIGEST));
    let krate = exchange.started.join("crates/spdk-sys");
    let sum = |file: &&str| format!("{}  {file}\n", hexdigest(&bytes(&krate.join(file))));
    let listing: String = GENERATOR_FILES.iter().map(sum).collect();
    let mut command = lane.command("bash");
    command
        .current_dir(&exchange.started)
        .arg(GENERATOR_DIGEST)
        .envs(exchange.env());
    let step = lane.run(command);
    exchange.made("the generator digest");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let digest = format!("{}\n", hexdigest(listing.as_bytes()));
    assert_eq!(step.stdout, digest, "{}", step.stderr);
}

/// A relative `TMPDIR` has no directory to stand in where the caller's working directory is
/// gone. `measure`, started by an absolute path from a directory that a start-up file removes,
/// prints its measurement under an absolute `TMPDIR`. Under a relative one it exits nonzero and
/// prints none, where an `export` of the failed answer of the program `pwd` would pass the
/// failure over and name a directory under the root.
#[test]
fn measure_refuses_a_relative_tmpdir_under_a_working_directory_that_is_gone() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let (gone, measured) = (lane.path("gone"), lane.path("measured"));
    made(&measured);
    let startup = lane.path("gone.sh");
    let removal = format!("rmdir {}\nunset BASH_ENV\n", shell_word(&gone));
    written(&startup, removal);
    let measure = |tmpdir: &OsStr| {
        made(&gone);
        let mut command = lane.command("bash");
        command
            .current_dir(&gone)
            .arg(krate.join("native/install.sh"))
            .arg("measure")
            .args([install.join("lib"), install.join("include")])
            .arg(&measured)
            .env("BASH_ENV", &startup)
            .env("TMPDIR", tmpdir);
        let step = lane.run(command);
        assert!(absent(&gone), "the start-up file removed no directory");
        step
    };
    let step = measure(lane.path("tmp").as_os_str());
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(step.stdout.starts_with("Patches: "), "{}", step.stdout);
    let step = measure(OsStr::new("tmp"));
    assert_ne!(step.code, Some(0), "{}", step.stdout);
    assert_eq!(step.stdout, "", "{}", step.stderr);
}

/// A FIFO under a patch's name, ahead of a good patch in the order of the names, ends `measure`
/// and `build` with a line that names the entry, each inside 20 seconds: the tool opens the
/// entry without waiting for a writer and refuses it as no regular file, where an open that
/// waits never ends. `measure` prints no `Patches` line. `build` starts no `configure`, leaves
/// no entry at its prefix and no tree in its scratch directory, and the record keeps its bytes.
#[test]
fn a_fifo_under_a_patch_s_name_ends_the_measure_and_the_build_inside_their_limit() {
    let lane = Lane::new();
    let patched = Patched::new(&lane, ":");
    let machine = machine();
    let head = record_head(&machine, HEADER_DIGEST);
    let krate = scratch_crate(&lane);
    let record = stub_record(&krate, &machine);
    written(&record, &head);
    let good = [("0002-top.patch", one_line_patch("top.c", "one", "two"))];
    patch_set(&krate, &good);
    let pipe = krate.join("native/patches/0001-pipe.patch");
    drop(ran("mkfifo", &[pipe.as_os_str()], None));
    let refusal = "native/patches/0001-pipe.patch cannot be hashed: the entry is no regular file";
    for row in ["measure", "build"] {
        let begun = Instant::now();
        let step = match row {
            "measure" => patched.measure(lane.dir(), &[]),
            _ => patched.build(lane.dir(), &[]),
        };
        let taken = begun.elapsed();
        assert_ne!(step.code, Some(0), "{row}: {}", step.stdout);
        assert!(step.stderr.contains(refusal), "{row}: {}", step.stderr);
        assert!(!step.stdout.contains("Patches: "), "{row}: {}", step.stdout);
        assert!(taken < FIFO_LIMIT, "{row} took {taken:?}");
    }
    let none: Vec<OsString> = Vec::new();
    assert!(absent(&patched.seen), "configure started behind the FIFO");
    assert!(
        absent(&patched.install),
        "the refused build left an entry at its prefix"
    );
    assert_eq!(
        entries(&patched.scratch),
        none,
        "the refused build left a tree"
    );
    assert_eq!(read(&record), head, "the refused build wrote its record");
}

/// `measure` states the digest of the build inputs under a start-up file that gives a name of
/// the script an attribute or makes it a reference. The script unsets each name it assigns
/// ahead of its first assignment, so `CONFIGURE` and `MAKE_VARIABLES` hold the words the script
/// writes, where `declare -u` turns each word to upper case, `declare -i` reads it as
/// arithmetic and `declare -n` sends it to another name, and `measure` then prints `stale` at
/// exit 0 or ends on the shell's own error. A name the file makes read-only does not unset:
/// `measure` exits nonzero with a line that names it and prints no measurement.
#[test]
fn measure_states_the_build_inputs_under_a_start_up_file_that_gives_a_name_an_attribute() {
    let lane = Lane::new();
    let patched = Patched::new(&lane, ":");
    scratch_crate(&lane);
    recorded_inputs(&patched.staged);
    let inputs = bytes(&patched.staged.join("share/spdk-sys/build-inputs.txt"));
    let line = format!("\nBuild inputs: {}\n", hexdigest(&inputs));
    let startup = lane.path("attribute.sh");
    let measure = |declaration: &str| {
        written(&startup, format!("{declaration}\nunset BASH_ENV\n"));
        patched.measure(lane.dir(), &[("BASH_ENV", startup.as_os_str())])
    };
    for declaration in [
        "declare -u CONFIGURE",
        "declare -i MAKE_VARIABLES",
        "declare -n CONFIGURE=MAKE_VARIABLES",
    ] {
        let step = measure(declaration);
        assert_eq!(step.code, Some(0), "{declaration}: {}", step.stderr);
        assert!(
            step.stdout.contains(&line),
            "{declaration}: {}",
            step.stdout
        );
    }
    let step = measure("declare -r CONFIGURE");
    assert_ne!(step.code, Some(0), "{}", step.stdout);
    assert_eq!(step.stdout, "", "{}", step.stderr);
    let refusal = "install.sh: the name CONFIGURE does not unset";
    assert!(step.stderr.contains(refusal), "{}", step.stderr);
}

/// `code_lines` returns the lines of the checkout's `script` that are no comment.
fn code_lines(script: &str) -> Vec<String> {
    let text = read(&top().join(script));
    let lines = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'));
    lines.map(str::to_owned).collect()
}

/// A text row over the three scripts that work on the checkout they stand in. No line of the
/// install script ahead of its `unset GLOBSORT` holds an asterisk outside a comment, so that
/// line stands ahead of the script's first glob. No line of the three holds a process
/// substitution outside a comment: a Bash before 5.1 in POSIX mode does not parse one. The
/// reading that looks for a substitution finds the one planted in a line of its own.
#[test]
fn the_native_scripts_unset_globsort_ahead_of_a_glob_and_hold_no_process_substitution() {
    let substituted = |line: &str| line.contains("<(") || line.contains(">(");
    let planted = "  cmp -s <(printf '%s' \"$source\") \"$text\"";
    assert!(
        substituted(planted),
        "the reading passes a planted substitution"
    );
    let install = code_lines(INSTALL);
    let unset = install
        .iter()
        .position(|line| line.starts_with("unset GLOBSORT "));
    let unset = unset.expect("the install script unsets GLOBSORT");
    let glob = install.iter().position(|line| line.contains('*'));
    let glob = glob.expect("the install script holds a glob");
    assert!(
        unset < glob,
        "a glob stands ahead of `unset GLOBSORT`: {}",
        install[glob]
    );
    for script in [INSTALL, DIGEST, GENERATOR_DIGEST] {
        for line in code_lines(script) {
            assert!(
                !substituted(&line),
                "{script} holds a process substitution: {line}"
            );
        }
    }
}

/// The statement by which the install script unsets its names stands ahead of the script's
/// first assignment and holds each name the script assigns outside a function: by `NAME=` at
/// the start of a line, and as the variable of a `for` on a line of no function, the arm of its
/// last `case` among them. It also holds the eight names that the stop and `record` assign in a
/// function without `local`. A name left out keeps the attribute a start-up file gave it. The
/// reading takes a function from the line that opens it to the closing brace or parenthesis at
/// a first column.
#[test]
fn the_install_script_unsets_each_name_it_assigns_outside_a_function() {
    let install = code_lines(INSTALL);
    let start = install.iter().position(|line| line.starts_with("plain "));
    let start = start.expect("the install script unsets its names by one statement");
    let statement = install[start..].iter();
    let words: BTreeSet<&str> = statement
        .take_while(|line| line.starts_with("plain ") || line.starts_with("  "))
        .flat_map(|line| line.split_whitespace())
        .collect();
    let opens = Regex::new(r"^\w+\(\) [{(]$").expect("the pattern compiles");
    let assigned = Regex::new(r"^\s*(\w+)\+?=|\bfor (\w+)\b").expect("the pattern compiles");
    let mut inside = false;
    let assigned_in_functions = "lock group stopped starting earlier tree work probes";
    let mut names: BTreeSet<&str> = assigned_in_functions.split(' ').collect();
    for (index, line) in install.iter().enumerate() {
        if inside {
            inside = line != "}" && line != ")";
        } else if opens.is_match(line) {
            inside = true;
        } else {
            for found in assigned.captures_iter(line) {
                let name = found.get(1).or_else(|| found.get(2));
                names.insert(name.expect("one group matched").as_str());
                assert!(start < index, "{line} stands ahead of the statement");
            }
        }
    }
    assert!(
        names.contains("CONFIGURE") && names.contains("line"),
        "{names:?}"
    );
    let left: Vec<&&str> = names.difference(&words).collect();
    assert!(left.is_empty(), "the statement unsets none of {left:?}");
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
    stand_in_install(&lane, &lane.path("install"), &ARCHIVES);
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
    asked_over(&lane, &used.join("lib/pkgconfig"));
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&install)
        .arg("--target-arch=stub")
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
    stand_in_install(&lane, &lane.path("install"), &ARCHIVES);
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
    let unguarded = read(&answers);
    assert!(unguarded.contains(ASKED_OVER), "{unguarded}");
    written(&answers, unguarded.replace(ASKED_OVER, ""));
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
    asked_over(&lane, &link.join("lib/pkgconfig"));
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&link)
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
    let built = read(&install.join("share/spdk-sys/build.txt"));
    assert!(built.contains(&digest), "{built}");
    assert!(!recorded.contains("Build inputs: "), "{recorded}");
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
    asked_over(&lane, &link.join("lib/pkgconfig"));
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&link)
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
    stand_in_install(&lane, &lane.path("install"), &ARCHIVES);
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
    asked_over(&lane, &used.join("lib/pkgconfig"));
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("build")
        .arg(&install)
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

#[test]
fn a_second_build_of_the_same_inputs_in_another_tree_keeps_the_record_of_the_first() {
    let lane = Lane::new();
    let rig = Rig::new(&lane);
    if rig.refused_for_its_path(&lane) {
        return;
    }
    let receipt = rig.install.join("share/spdk-sys/build.txt");
    let step = rig.build(&lane, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let (first, recorded) = (read(&receipt), read(&rig.record));
    let lineage: Vec<&str> = recorded.lines().skip(3).collect();
    let prefixes = ["Source: ", "Patches: "];
    assert_eq!(lineage.len(), prefixes.len(), "{recorded}");
    for (line, prefix) in lineage.iter().zip(prefixes) {
        assert!(line.starts_with(prefix), "{recorded}");
    }
    removed(&rig.install);
    rebuilt(&lane, &rig.staged.join("lib/librte_eal.a"));
    let other = lane.path("build-tmp-other");
    made(&other);
    let step = rig.build(&lane, &[("TMPDIR", other.as_os_str())]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let second = read(&receipt);
    let differing: Vec<(&str, &str)> = first
        .lines()
        .zip(second.lines())
        .filter(|(one, other)| one != other)
        .collect();
    assert_eq!(differing.len(), 1, "{first}{second}");
    let (one, other) = differing[0];
    assert!(one.starts_with("Archive: "), "{one}");
    assert!(other.ends_with("  librte_eal.a"), "{other}");
    assert_eq!(first.lines().count(), second.lines().count());
    assert_eq!(read(&rig.record), recorded);
}

#[test]
fn a_part_0xd84_build_keeps_and_passes_the_record_of_a_part_0xd4f_build() {
    let lane = Lane::new();
    let rig = Rig::new(&lane);
    if rig.refused_for_its_path(&lane) {
        return;
    }
    written(&rig.krate.join("native/patches/0001-fix.patch"), PATCH);
    let share = rig.install.join("share/spdk-sys");
    let register = lane.path("midr_el1");
    let built = |midr: &str| {
        removed(&rig.install);
        written(&register, midr);
        let step = rig.build_on(&lane, &register);
        assert_eq!(step.code, Some(0), "{midr}: {}", step.stderr);
        let inputs = read(&share.join("build-inputs.txt"));
        (read(&share.join("build.txt")), inputs, read(&rig.record))
    };
    let (receipt, inputs, recorded) = built("0x00000000410fd4f1\n");
    let platform = " -Dplatform=v2\n";
    assert!(!inputs.contains(platform), "{inputs}");
    let lineage: Vec<&str> = recorded.lines().skip(3).collect();
    let one_patch = [("0001-fix.patch", PATCH)];
    let patches = format!("Patches: {}", set_digest(&one_patch));
    let source = format!("Source: SPDK {} DPDK {}", rig.spdk, rig.dpdk);
    assert_eq!(lineage, [source.as_str(), patches.as_str()], "{recorded}");
    let (other_receipt, other_inputs, other_recorded) = built("0x00000000410fd841\n");
    let flags = format!("make DPDKBUILD_FLAGS=-Denable_driver_sdk=true{platform}");
    assert_eq!(other_inputs.matches(&flags).count(), 1, "{other_inputs}");
    let differing: Vec<(&str, &str)> = receipt
        .lines()
        .zip(other_receipt.lines())
        .filter(|(one, other)| one != other)
        .collect();
    let digest = |inputs: &str| format!("Build inputs: {}", hexdigest(inputs.as_bytes()));
    let (one, other) = (digest(&inputs), digest(&other_inputs));
    assert_eq!(differing, [(one.as_str(), other.as_str())], "{receipt}");
    assert_eq!(receipt.lines().count(), other_receipt.lines().count());
    assert_eq!(other_recorded, recorded);
    let built = other_recorded.lines().skip(3);
    let built: String = built.map(|line| format!("{line}\n")).collect();
    assert_eq!(built.lines().count(), 2, "{other_recorded}");
    let pins = [
        ("SPDK_COMMIT", Some(rig.spdk.as_str())),
        ("DPDK_COMMIT", Some(rig.dpdk.as_str())),
    ];
    fs::remove_file(lane.bin().join("git")).expect("the build's stand-in git is removed");
    let (step, record, evidence) =
        preflight_under(&lane, &rig.machine, &built, Some(&one_patch), &pins);
    let failure = kept(&evidence.join("failure.txt"), &step, "part 0xd84");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let native = kept(&evidence.join("native.txt"), &step, "part 0xd84");
    let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
    assert!(native.contains(&line), "{native}");
    let measured = lineage_of(&lane, &rig.install, &rig.krate.join("native/install.sh"));
    assert!(measured.contains(&format!("{other}\n")), "{measured}");
}

#[test]
fn the_controlled_build_records_the_patch_set_it_applied() {
    let lane = Lane::new();
    let rig = Rig::new(&lane);
    if rig.refused_for_its_path(&lane) {
        return;
    }
    let patches = rig.krate.join("native/patches");
    let names = ["0001-first.patch", "0002-second.patch"];
    let lay = || {
        for name in names {
            written(&patches.join(name), name);
        }
    };
    lay();
    let digest = set_digest(&names.map(|name| (name, name)));
    let applied = lane.path("applied");
    let record = bytes(&rig.record);
    let build_txt = rig.install.join("share/spdk-sys/build.txt");
    let entry = patches.join("0003-entry.patch");
    made(&entry);
    let step = rig.build(&lane, &[("STUB_APPLIED", applied.as_os_str())]);
    refused(
        &step,
        "native-install: native/patches/0003-entry.patch cannot be hashed: the entry is no regular \
         file",
    );
    assert!(absent(&applied), "the refused build applied a patch");
    assert!(absent(&rig.install), "the refused build installed");
    fs::remove_dir(&entry).unwrap_or_else(|error| panic!("{}: {error}", entry.display()));
    let step = rig.build(
        &lane,
        &[
            ("STUB_UNAPPLIED", OsStr::new(names[1])),
            ("STUB_APPLIED", applied.as_os_str()),
        ],
    );
    refused(&step, "/0002-second.patch: patch does not apply");
    let named = step.stderr.contains("native-install: git -C ");
    assert!(named, "the refusal names no git command: {}", step.stderr);
    assert_eq!(read(&applied), names[0], "git apply read other bytes");
    assert!(absent(&rig.install), "the refused build installed");
    fs::remove_file(&applied).unwrap_or_else(|error| panic!("{}: {error}", applied.display()));
    let first = patches.join(names[0]);
    let step = rig.build(
        &lane,
        &[
            ("STUB_PATCH", first.as_os_str()),
            ("STUB_APPLIED", applied.as_os_str()),
        ],
    );
    refused(
        &step,
        "native/patches holds other patches than the build applied",
    );
    assert_ne!(read(&first), names[0], "the stand-in git changed no patch");
    assert_eq!(read(&applied), names.concat(), "git apply read other bytes");
    assert!(absent(&build_txt), "the refused build wrote build.txt");
    let kept = bytes(&rig.record) == record;
    assert!(kept, "the refused build changed the record");
    removed(&rig.install);
    fs::remove_file(&applied).unwrap_or_else(|error| panic!("{}: {error}", applied.display()));
    lay();
    let step = rig.build(&lane, &[("STUB_APPLIED", applied.as_os_str())]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(read(&applied), names.concat(), "git apply read other bytes");
    let line = format!("Patches: {digest}\n");
    for path in [&rig.record, &build_txt] {
        let text = read(path);
        assert!(text.contains(&line), "{}: {text}", path.display());
    }
}

#[test]
fn measure_refuses_a_failed_read_of_the_build_inputs() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let script = krate.join("native/install.sh");
    recorded_inputs(&install);
    let recorded = lineage_of(&lane, &install, &script);
    assert!(!recorded.contains("Build inputs: stale"), "{recorded}");
    let failing = "#!/usr/bin/env bash\nPATH=${PATH#*:} tr \"$@\"\nexit 1\n";
    let failing = stand_in(&lane, "failing-tr", "tr", failing, &[]);
    let failing = failing.to_str().expect("PATH is UTF-8");
    let step = measured(&lane, &install, &script, &[("PATH", failing)]);
    refused(&step, "/share/spdk-sys/build-inputs.txt failed");
    assert_eq!(step.stdout, "", "a failed read of the build inputs");
}

#[test]
fn the_controlled_build_refuses_where_an_allocation_behind_its_install_fails() {
    let lane = Lane::new();
    let rig = Rig::new(&lane);
    if rig.refused_for_its_path(&lane) {
        return;
    }
    let record = bytes(&rig.record);
    let count = lane.path("mktemp-calls");
    let failing = stand_in(&lane, "failing", "mktemp", FAILING_MKTEMP, &[lane.bin()]);
    let build_txt = rig.install.join("share/spdk-sys/build.txt");
    let unmade = "mktemp: the stand-in makes no entry";
    for (fails, reason, built) in [
        (1, unmade, false),
        (2, unmade, false),
        (3, "install.sh: making a scratch directory", true),
        (4, unmade, true),
    ] {
        let step = rig.build(
            &lane,
            &[
                ("PATH", failing.as_os_str()),
                ("STUB_COUNT", count.as_os_str()),
                ("STUB_FAILS", OsStr::new(&fails.to_string())),
            ],
        );
        refused(&step, reason);
        assert_eq!(read(&count), "call\n".repeat(fails), "call {fails}");
        assert_eq!(!absent(&build_txt), built, "call {fails}");
        let kept = bytes(&rig.record) == record;
        assert!(kept, "call {fails}: the refused build changed the record");
        removed(&rig.install);
        fs::remove_file(&count).unwrap_or_else(|error| panic!("{}: {error}", count.display()));
    }
}

#[test]
fn the_controlled_build_leaves_no_receipt_behind_a_copy_that_fails_midway() {
    let lane = Lane::new();
    let rig = Rig::new(&lane);
    if rig.refused_for_its_path(&lane) {
        return;
    }
    let record = bytes(&rig.record);
    let cut = stand_in(&lane, "cut-cat", "cat", CUT_CAT, &[lane.bin()]);
    let step = rig.build(&lane, &[("PATH", cut.as_os_str())]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let share = rig.install.join("share/spdk-sys");
    assert!(
        !absent(&share.join("build-inputs.txt")),
        "the build reached no write of its receipt: {}",
        step.stderr
    );
    assert!(
        absent(&share.join("build.txt")),
        "the copy that failed midway left a receipt: {}",
        step.stderr
    );
    let kept = bytes(&rig.record) == record;
    assert!(kept, "the failed build changed the record");
}

struct Recorder {
    lane: Lane,
    krate: PathBuf,
    record: PathBuf,
    head: String,
    install: PathBuf,
    script: PathBuf,
}

const OLD: &str = "Source: SPDK old DPDK old\n";

impl Recorder {
    fn new() -> Self {
        let lane = Lane::new();
        let install = lane.path("install");
        stand_in_install(&lane, &install, &ARCHIVES);
        stand_in_pkg_config(&lane);
        let krate = scratch_crate(&lane);
        let machine = machine();
        let record = stub_record(&krate, &machine);
        let head = record_head(&machine, HEADER_DIGEST);
        written(&record, format!("{head}{OLD}{}", Self::gone()));
        let script = krate.join("native/install.sh");
        Self {
            lane,
            krate,
            record,
            head,
            install,
            script,
        }
    }

    fn gone() -> String {
        format!("Archive: {}  libgone.a\n", "9".repeat(64))
    }

    fn run(&self, path: Option<&OsStr>) -> Run {
        asked_over(&self.lane, &self.install.join("lib/pkgconfig"));
        let mut command = self.lane.command("bash");
        command.arg(&self.script).arg("record").arg(&self.install);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        self.lane.run(command)
    }

    #[track_caller]
    fn refused_keeping(&self, reason: &str) {
        let before = bytes(&self.record);
        refused(&self.run(None), reason);
        let after = bytes(&self.record);
        assert!(after == before, "{reason}: the refusal changed the record");
    }

    fn source(&self) -> String {
        let text = read(&self.script);
        let pinned = |name: &str| {
            let pattern =
                Regex::new(&format!(r"(?m)^{name}=(\w+)$")).expect("the pattern compiles");
            let found = pattern.captures(&text);
            found.unwrap_or_else(|| panic!("the install script sets {name}"))[1].to_owned()
        };
        format!(
            "Source: SPDK {} DPDK {}",
            pinned("SPDK_COMMIT"),
            pinned("DPDK_COMMIT")
        )
    }

    fn build(&self) -> PathBuf {
        self.install.join("share/spdk-sys/build.txt")
    }

    fn receipt(&self) -> String {
        recorded_inputs(&self.install);
        let measure = lineage_of(&self.lane, &self.install, &self.script);
        written(&self.build(), format!("{}\n{measure}", self.source()));
        measure
    }

    fn generated(&self) -> Vec<OsString> {
        let mut names = entries(&self.krate.join("src/generated"));
        names.sort();
        names
    }
}

#[test]
fn the_controlled_build_writes_the_lineage_and_only_from_its_own_record() {
    let recorder = Recorder::new();
    let (record, head, install) = (&recorder.record, &recorder.head, &recorder.install);
    let (lane, krate, script) = (&recorder.lane, &recorder.krate, &recorder.script);
    let gone = Recorder::gone();
    recorder.refused_keeping("only the controlled build writes a lineage");
    let share = install.join("share/spdk-sys");
    assert!(
        absent(&share),
        "the refused record made {}",
        share.display()
    );
    let measure = recorder.receipt();
    let made_inputs = !absent(&share.join("build-inputs.txt"));
    assert!(made_inputs, "recorded_inputs made no {}", share.display());
    let build = recorder.build();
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
    let source = recorder.source();
    let (spdk, dpdk) = (script_pin("SPDK_COMMIT"), script_pin("DPDK_COMMIT"));
    for other in others {
        assert_ne!(other, measure, "the row changes the measurement");
        written(&build, format!("{source}\n{other}"));
        recorder.refused_keeping("measures other than its controlled build");
    }
    for unpinned in [
        "Source: SPDK a DPDK b".to_owned(),
        source.replace(&dpdk, &"0".repeat(40)),
        source.replace(&spdk, &"0".repeat(40)),
        source.replace(" DPDK ", "  DPDK "),
    ] {
        assert_ne!(unpinned, source, "the row changes the Source line");
        written(&build, format!("{unpinned}\n{measure}"));
        let reason = format!("not the pinned SPDK {spdk} and DPDK {dpdk}");
        recorder.refused_keeping(&reason);
    }
    written(&build, format!("{source}\n{measure}"));
    let digest = "1".repeat(64);
    written(
        record,
        format!("{}{OLD}", head.replace(HEADER_DIGEST, &digest)),
    );
    let reason = format!(
        "records headers with digest {digest}, and this install's headers digest {HEADER_DIGEST}; \
         run regenerate.sh against this install, then install.sh record"
    );
    recorder.refused_keeping(&reason);
    let kept = read(record);
    assert!(
        kept.contains(OLD),
        "the refused record lost its lineage: {kept}"
    );
    written(record, format!("{head}{OLD}{gone}"));
    // `record` requires the checkout's record path to name a regular file directly.
    let aside = krate.join("src/generated/aside");
    fs::rename(record, &aside).unwrap_or_else(|error| panic!("{}: {error}", aside.display()));
    linked(&aside, record);
    let before = bytes(&aside);
    refused(
        &recorder.run(None),
        "is a link; record rewrites a regular file of this checkout",
    );
    assert!(
        bytes(&aside) == before,
        "the refusal wrote through the link"
    );
    removed(record);
    fs::rename(&aside, record).unwrap_or_else(|error| panic!("{}: {error}", record.display()));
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
    asked_over(lane, &install.join("lib/pkgconfig"));
    let mut command = lane.command("bash");
    command
        .arg(script)
        .arg("record")
        .arg(install)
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
    written(record, format!("{head}{OLD}{gone}"));
    let upper = "A".repeat(64);
    for answer in ["", "2222", upper.as_str()] {
        let script = format!("#!/usr/bin/env bash\necho '{answer}'\n");
        executable(&digest_script, &script);
        recorder.refused_keeping("which is no SHA-256 digest");
    }
    let digest = format!("#!/usr/bin/env bash\necho {HEADER_DIGEST}\n");
    executable(&digest_script, &digest);
    // Replacing the record preserves its original bytes at `second`.
    let second = lane.path("second-name");
    fs::hard_link(record, &second).unwrap_or_else(|error| panic!("{}: {error}", second.display()));
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let rewritten = read(record);
    let lineage = format!("{source}\n{}", inputs_of(&measure));
    assert_eq!(rewritten, format!("{head}{lineage}"));
    assert_eq!(
        read(&second),
        format!("{head}{OLD}{gone}"),
        "record wrote through the record's second hard link"
    );
    assert_eq!(
        recorder.generated(),
        [OsString::from("installs"), OsString::from("lock")],
        "record left its temporary file"
    );
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let again = read(record);
    assert_eq!(again, rewritten, "a second record changes the bytes");
    for one_build in ["Build inputs: ", "Compilers: ", "Configure: ", "Archive: "] {
        assert!(measure.contains(one_build), "{measure}");
        let kept = rewritten.contains(one_build);
        assert!(!kept, "the record holds a `{one_build}` line: {rewritten}");
    }
    let appended = rewritten.contains("libgone.a");
    assert!(!appended, "the record keeps the old lineage: {rewritten}");
    written(record, head.replace("-march=stub", "-march=other"));
    recorder.refused_keeping("-march=other -mrtm -Inative`, not this install's");
    let between = "-I/elsewhere/include -DNDEBUG -include";
    written(
        record,
        head.replace("-I/elsewhere/include -include", between),
    );
    let reason = "-DNDEBUG -include rte_config.h -march=stub -mrtm -Inative`, not this install's";
    recorder.refused_keeping(reason);
}

#[test]
fn record_refuses_a_receipt_cut_of_its_last_line_feed() {
    let recorder = Recorder::new();
    let measure = recorder.receipt();
    let cut = format!("{}\n{}", recorder.source(), measure.trim_end());
    assert_eq!(format!("{cut}\n"), read(&recorder.build()));
    written(&recorder.build(), cut);
    recorder.refused_keeping("measures other than its controlled build");
}

#[test]
fn record_refuses_a_receipt_whose_source_line_is_other_than_the_pinned_commits() {
    let recorder = Recorder::new();
    let measure = recorder.receipt();
    written(
        &recorder.build(),
        format!("Source: SPDK a DPDK b\n{measure}"),
    );
    recorder.refused_keeping(&format!(
        "names `Source: SPDK a DPDK b`, not the pinned SPDK {} and DPDK {}",
        script_pin("SPDK_COMMIT"),
        script_pin("DPDK_COMMIT")
    ));
}

/// A `pkg-config` that prints an answer and then exits 1 gives a reader of a here-string, which
/// keeps no exit status, that answer as an install's. `record` asks through the tool's word
/// `answer` and stops at exit 1 with the word's line, which names the query and its exit status,
/// for the flags query and for the libraries query alike, and leaves the record as it stood.
#[test]
fn record_refuses_a_flags_query_that_printed_its_line_and_then_failed() {
    let recorder = Recorder::new();
    recorder.receipt();
    let bin = recorder.lane.bin();
    let real = bin.join("pkg-config-of-the-install");
    fs::rename(bin.join("pkg-config"), &real)
        .unwrap_or_else(|error| panic!("{}: {error}", real.display()));
    for query in [
        "--cflags libdpdk spdk_nvme spdk_env_dpdk",
        "--static --libs libdpdk",
    ] {
        let failing = format!(
            "#!/usr/bin/env bash\n{} \"$@\" || exit\n[ \"$*\" != '{query}' ] || exit 1\n",
            shell_word(&real)
        );
        executable(&bin.join("pkg-config"), &failing);
        recorder.refused_keeping(&format!("pkg-config {query} ended with status 1 "));
    }
}

/// `record` takes its record's target line from the tool's word `target-line`, which reads the
/// stored bytes of `record`'s copy and refuses a line outside the form in which the crate's
/// build reads a record. A record whose flags a tab or two spaces part, which a script that parts
/// a line at every blank compares as the install's own line, and one whose line holds a NUL
/// byte, which a command substitution drops, are each refused with the word's line and the
/// script's, and the record stays as it stood. The same record with single spaces between its
/// flags is the install's, and `record` writes its lineage.
#[test]
fn record_refuses_a_record_whose_target_line_is_outside_the_form_the_build_reads() {
    let recorder = Recorder::new();
    recorder.receipt();
    let behind = format!("{OLD}{}", Recorder::gone());
    for (row, from, to) in [
        ("a tab", " -include ", "\t-include "),
        ("two spaces", " -include ", "  -include "),
        ("a NUL byte", "-march=stub", "-march=\0stub"),
    ] {
        let head = recorder.head.replacen(from, to, 1);
        assert_ne!(head, recorder.head, "{row}");
        written(&recorder.record, format!("{head}{behind}"));
        recorder.refused_keeping(" holds the target line `Target: ");
        recorder.refused_keeping(" holds a target line that the crate's build does not read");
    }
    written(&recorder.record, format!("{}{behind}", recorder.head));
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(step.stdout.contains("wrote the lineage of "), "{step:?}");
}

/// `record` takes its record's header digest from the tool's word `header-digest`, which reads
/// the stored bytes of `record`'s copy as the crate's build reads them. A record whose digest
/// holds a NUL byte among its digits is refused with the word's line and the script's, and
/// stays as it stood: a command substitution over the line drops the byte, so a script that read
/// the line itself compared the digits alone, found the install's digest and wrote the lineage
/// into a record that the build refuses. A record whose every line a carriage return and a line
/// feed end is the install's, as it is to the build, and `record` writes its lineage, where
/// that script kept the carriage return in the digest and refused the record.
#[test]
fn record_reads_a_record_s_header_digest_as_the_build_reads_it() {
    let recorder = Recorder::new();
    recorder.receipt();
    let behind = format!("{OLD}{}", Recorder::gone());
    let (ahead, rest) = HEADER_DIGEST.split_at(32);
    let holed = format!("{ahead}\0{rest}");
    let head = recorder.head.replacen(HEADER_DIGEST, &holed, 1);
    assert_ne!(head, recorder.head);
    written(&recorder.record, format!("{head}{behind}"));
    recorder.refused_keeping(" holds the header digest `");
    recorder.refused_keeping(" holds no header digest that the crate's build reads");
    let returned = format!("{}{behind}", recorder.head).replace('\n', "\r\n");
    written(&recorder.record, returned);
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(step.stdout.contains("wrote the lineage of "), "{step:?}");
}

/// `record` joins its install's flags into a target line and `normalize` parts a line into
/// words, each under an `IFS` of its own. Under a start-up file that sets `IFS` to a comma, a
/// script that joined and parted by that value compared a line whose flags commas join: it
/// took a record of that line, which the crate's build matches with no install, and wrote the
/// lineage into it. `record` refuses that record with both lines and keeps it, and writes the
/// lineage into the record whose flags single spaces part; `normalize` gives a line of single
/// spaces the form it gives without the file.
#[test]
fn record_joins_and_parts_a_target_line_under_an_ifs_of_its_own() {
    let recorder = Recorder::new();
    recorder.receipt();
    let lane = &recorder.lane;
    let startup = lane.path("startup.sh");
    written(&startup, "IFS=,\n");
    let started = |words: &[&OsStr]| {
        asked_over(lane, &recorder.install.join("lib/pkgconfig"));
        let mut command = lane.command("bash");
        command
            .arg(&recorder.script)
            .args(words)
            .env("BASH_ENV", &startup);
        lane.run(command)
    };
    let record = [OsStr::new("record"), recorder.install.as_os_str()];
    let behind = format!("{OLD}{}", Recorder::gone());
    let root = recorder.install.join("include");
    let own = format!(
        "-I{} -include rte_config.h -march=stub -mrtm",
        root.display()
    );
    let (target, rest) = recorder.head.split_once('\n').expect("the head's lines");
    let (ahead, _) = target.split_once("Flags: ").expect("the line's flags");
    let joined = format!("{ahead}Flags: {} -Inative", own.replace(' ', ","));
    let spaced = format!("{ahead}Flags: {own} -Inative");
    written(&recorder.record, format!("{joined}\n{rest}{behind}"));
    let before = bytes(&recorder.record);
    let reason = format!("records `{joined}`, not this install's `{spaced}`");
    refused(&started(&record), &reason);
    assert!(
        bytes(&recorder.record) == before,
        "the refusal changed the record"
    );
    written(&recorder.record, format!("{}{behind}", recorder.head));
    let step = started(&record);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(step.stdout.contains("wrote the lineage of "), "{step:?}");
    let step = started(&[OsStr::new("normalize"), OsStr::new(&spaced)]);
    let form =
        format!("{ahead}Flags: -I<includedir> -include rte_config.h -march=stub -mrtm -Inative\n");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(step.stdout, form, "{}", step.stderr);
}

#[test]
fn record_refuses_a_record_that_holds_a_field_behind_a_carriage_return() {
    let recorder = Recorder::new();
    recorder.receipt();
    for ahead in ["Note: n", "Source: SPDK old DPDK old", "Patches: old"] {
        let kept = format!("{}{ahead}\r{}", recorder.head, Recorder::gone());
        written(&recorder.record, kept);
        recorder.refused_keeping("is no install record: a record holds one `Output: ` line");
    }
}

#[test]
fn record_keeps_each_line_of_a_record_that_holds_a_nul_byte() {
    let recorder = Recorder::new();
    let measure = recorder.receipt();
    let patches = measure
        .lines()
        .next()
        .expect("the measurement holds a line");
    let notes = format!(
        "{}Note: \0\n{}",
        "Note: n\n".repeat(16 * 1024),
        "Note: m\n".repeat(1024)
    );
    written(
        &recorder.record,
        format!("{}{notes}{OLD}{}", recorder.head, Recorder::gone()),
    );
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let expected = format!("{}{notes}{}\n{patches}\n", recorder.head, recorder.source());
    assert!(
        bytes(&recorder.record) == expected.as_bytes(),
        "the record lost a line behind its NUL byte"
    );
}

#[test]
fn record_leaves_the_record_as_it_stood_behind_a_copy_that_fails_midway() {
    let recorder = Recorder::new();
    recorder.receipt();
    let behind = [recorder.lane.bin()];
    let cut = stand_in(&recorder.lane, "cut-cat", "cat", CUT_CAT, &behind);
    let before = bytes(&recorder.record);
    let step = recorder.run(Some(&cut));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let after = bytes(&recorder.record);
    assert!(
        after == before,
        "a copy that fails midway changed the record: {}",
        step.stderr
    );
    assert_eq!(
        recorder.generated(),
        [OsString::from("installs"), OsString::from("lock")],
        "the failed write left a file"
    );
}

#[test]
fn record_gives_the_record_it_writes_the_mode_of_the_record_it_replaces() {
    use std::os::unix::fs::PermissionsExt;
    let recorder = Recorder::new();
    recorder.receipt();
    let record = &recorder.record;
    let replaced = fs::Permissions::from_mode(0o640);
    fs::set_permissions(record, replaced).expect("the record takes a mode");
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(step.stdout.contains("wrote the lineage"), "{}", step.stdout);
    let written = fs::metadata(record).expect("the record stands");
    assert_eq!(written.permissions().mode() & 0o7777, 0o640);
}

#[test]
fn record_refuses_a_lineage_that_takes_a_record_of_one_mebibyte_past_the_readers_bound() {
    let recorder = Recorder::new();
    recorder.receipt();
    let line = "Note: n\n";
    let room = (1 << 20) - recorder.head.len();
    let notes = format!(
        "{}{}",
        "N".repeat(room % line.len()),
        line.repeat(room / line.len())
    );
    let record = format!("{}{notes}", recorder.head);
    assert_eq!(record.len(), 1 << 20, "the record holds one mebibyte");
    written(&recorder.record, record);
    recorder.refused_keeping("it holds more than 1048576 bytes");
    let shorter = format!("{}{}", recorder.head, &notes[line.len() * 64..]);
    written(&recorder.record, &shorter);
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let kept = read(&recorder.record);
    let lineage = kept.strip_prefix(shorter.as_str());
    assert!(
        lineage.is_some_and(|lineage| lineage.starts_with(&recorder.source())),
        "a record with room for its lineage did not take it"
    );
}

#[test]
fn a_second_record_of_the_same_lineage_leaves_the_record_unwritten() {
    let recorder = Recorder::new();
    recorder.receipt();
    let record = &recorder.record;
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let written = bytes(record);
    let day = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(86_400);
    let opened = fs::File::options().write(true).open(record);
    let opened = opened.unwrap_or_else(|error| panic!("{}: {error}", record.display()));
    opened.set_modified(day).expect("the record takes a time");
    drop(opened);
    let step = recorder.run(None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(
        bytes(record) == written,
        "a second record changes the bytes"
    );
    let kept = fs::metadata(record).and_then(|entry| entry.modified());
    assert_eq!(
        kept.expect("the record has a time"),
        day,
        "a second record of the same lineage wrote the record again"
    );
}

#[test]
fn measure_refuses_an_archive_entry_that_is_no_regular_file() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let script = krate.join("native/install.sh");
    let lib = install.join("lib");
    for (name, fifo) in [("libspdk_fifo.a", true), ("librte_dir.a", false)] {
        let entry = lib.join(name);
        match fifo {
            true => drop(ran("mkfifo", &[entry.as_os_str()], None)),
            false => made(&entry),
        }
        let step = measured(&lane, &install, &script, &[]);
        assert_eq!(step.code, Some(1), "{name}: {}", step.stdout);
        assert_eq!(step.stdout, "", "{name}");
        let reason = format!(
            "native-install: {} cannot be hashed: the entry is no regular file",
            entry.display()
        );
        assert!(step.stderr.contains(&reason), "{name}: {}", step.stderr);
        let gone = match fifo {
            true => fs::remove_file(&entry),
            false => fs::remove_dir(&entry),
        };
        gone.unwrap_or_else(|error| panic!("{}: {error}", entry.display()));
    }
}

#[test]
fn measure_escapes_an_archive_s_name_in_its_row_and_refuses_a_name_with_a_carriage_return() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let script = krate.join("native/install.sh");
    let lib = install.join("lib");
    let escaped = lib.join("librte_b\\s.a");
    copied(&lib.join("librte_eal.a"), &escaped);
    let step = measured(&lane, &install, &script, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let row = format!(
        "Archive: \\{}  librte_b\\\\s.a\n",
        hexdigest(&bytes(&escaped))
    );
    assert!(step.stdout.contains(&row), "{}", step.stdout);
    fs::remove_file(&escaped).unwrap_or_else(|error| panic!("{}: {error}", escaped.display()));
    let returned = lib.join("librte_c\rr.a");
    copied(&lib.join("librte_eal.a"), &returned);
    let step = measured(&lane, &install, &script, &[]);
    assert_eq!(step.code, Some(1), "{}", step.stdout);
    assert_eq!(step.stdout, "");
    let reason = "holds the entry `librte_c\\rr.a`, whose name holds a carriage return";
    assert!(step.stderr.contains(reason), "{}", step.stderr);
}

#[test]
fn record_stops_at_a_failed_scratch_step_of_its_own() {
    let lane = Lane::new();
    stand_in_install(&lane, &lane.path("install"), &ARCHIVES);
    stand_in_pkg_config(&lane);
    let stand_in = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "[ \"${{1-}}\" != -d ] || : > \"$RECORD_MADE_ITS_DIRECTORY\"\n",
            "exec {real} \"$@\"\n",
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
    let measure = lineage_of(&lane, &install, &script);
    let (spdk, dpdk) = (script_pin("SPDK_COMMIT"), script_pin("DPDK_COMMIT"));
    let source = format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    written(
        &install.join("share/spdk-sys/build.txt"),
        format!("{source}{measure}"),
    );
    let run = |row: &str, mode: u32| {
        written(&record, &head);
        let parent = lane.path(&format!("scratch-{row}"));
        directory(&parent, mode);
        let marker = lane.path(&format!("made-{row}"));
        asked_over(&lane, &install.join("lib/pkgconfig"));
        let mut command = lane.command("bash");
        command
            .arg(&script)
            .arg("record")
            .arg(&install)
            .env("TMPDIR", &parent)
            .env("RECORD_MADE_ITS_DIRECTORY", &marker);
        let step = lane.run(command);
        assert_eq!(
            entries(&parent),
            Vec::<OsString>::new(),
            "{row}: record left an entry in its scratch parent: {}",
            step.stderr
        );
        (step, parent, marker.exists())
    };
    let (step, _, made_its_directory) = run("admitted", 0o700);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(made_its_directory, "record started no mktemp -d");
    let lineage = format!("{source}{}", inputs_of(&measure));
    assert_eq!(read(&record), format!("{head}{lineage}"));
    let (step, parent, made_its_directory) = run("refused", 0o775);
    let line = format!(
        "native-install: the scratch directory {} is writable by its group or by other users \
         and has no sticky bit",
        parent.display()
    );
    refused(&step, &line);
    assert!(
        !made_its_directory,
        "record started mktemp -d behind the refusal: {}",
        step.stderr
    );
    assert_eq!(read(&record), head, "the refusal changed the record");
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
    stand_in_install(&lane, &lane.path("install"), &ARCHIVES);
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
        asked_over(&lane, &used.join("lib/pkgconfig"));
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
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
    stand_in_install(&lane, &lane.path("install"), &ARCHIVES);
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
        asked_over(&lane, &used.join("lib/pkgconfig"));
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/install.sh"))
            .arg("build")
            .arg(&install)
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
    let install = lane.path("install");
    stand_in_install(&lane, &install, &[&spdk[..], &rte[..], &isal[..]].concat());
    let lib = install.join("lib");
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
    let step = measured(&lane, &install, &script, &[("LC_ALL", "en_US.UTF-8")]);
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
    let rows: String = expected.iter().map(|row| format!("{row}\n")).collect();
    assert_eq!(lane.read("native-archive-rows.txt"), rows);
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

#[test]
fn measure_replaces_a_link_at_the_rows_name_and_keeps_the_bytes_of_its_target() {
    use std::os::unix::fs::MetadataExt;
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &[ARCHIVES[0], ARCHIVES[1], "libisal.a"]);
    let script = top().join(INSTALL);
    let (rows, kept) = (lane.path("native-archive-rows.txt"), lane.path("kept.txt"));
    for hard in [false, true] {
        written(&kept, "kept\n");
        if hard {
            fs::hard_link(&kept, &rows).unwrap_or_else(|error| panic!("{error}"));
        } else {
            linked(&kept, &rows);
        }
        let printed = lineage_of(&lane, &install, &script);
        assert_eq!(read(&kept), "kept\n", "hard link: {hard}");
        let status = fs::symlink_metadata(&rows).unwrap_or_else(|error| panic!("{error}"));
        assert!(status.file_type().is_file(), "hard link: {hard}");
        assert_eq!(status.nlink(), 1, "hard link: {hard}");
        let recorded = read(&rows);
        assert!(recorded.starts_with("Archive: "), "{recorded}");
        assert!(printed.ends_with(&recorded), "{printed}");
        let mut names: Vec<_> = entries(lane.dir())
            .into_iter()
            .filter(|name| name.to_string_lossy().starts_with("native-archive-rows."))
            .collect();
        names.sort();
        assert_eq!(names, [OsString::from("native-archive-rows.txt")]);
        fs::remove_file(&rows).unwrap_or_else(|error| panic!("{error}"));
        fs::remove_file(&kept).unwrap_or_else(|error| panic!("{error}"));
    }
}

/// `measure` writes each `Archive` row it prints to `native-archive-rows.txt`, in the printed order.
/// Each row ends with a line feed. A rebuilt `libisal.a` changes the file's SHA-256, and
/// `native-archives.txt`, which lists the `libspdk_` and `librte_` archives, keeps its bytes.
#[test]
fn a_rebuilt_isa_l_archive_changes_the_digest_of_the_archive_rows_measure_records() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &[ARCHIVES[0], ARCHIVES[1], "libisal.a"]);
    let script = top().join(INSTALL);
    let lib = install.join("lib");
    let recorded = |row: &str| {
        let printed = lineage_of(&lane, &install, &script);
        let rows: String = ["libisal.a", ARCHIVES[1], ARCHIVES[0]]
            .iter()
            .map(|name| {
                let sum = hexdigest(&bytes(&lib.join(name)));
                format!("Archive: {sum}  {name}\n")
            })
            .collect();
        assert_eq!(lane.read("native-archive-rows.txt"), rows, "{row}");
        assert!(printed.ends_with(&rows), "{row}: {printed}");
        let listing = hexdigest(&bytes(&lane.path("native-archives.txt")));
        (hexdigest(rows.as_bytes()), listing)
    };
    let (rows, listing) = recorded("as built");
    rebuilt(&lane, &lib.join("libisal.a"));
    let (changed, kept) = recorded("a rebuilt libisal.a");
    assert_ne!(changed, rows, "the rebuilt libisal.a hashes as the first");
    assert_eq!(kept, listing, "native-archives.txt lists libisal.a");
}

/// `measure` prints `Build inputs:` with the SHA-256 of the file's bytes where each configure
/// option and make variable stands on a line of its own, extra leading lines and a missing final
/// line feed included. It prints `stale` where the file lacks any one of its lines, carries a
/// trailing space on its first option or ends its lines with CRLF, and `unrecorded` where the file
/// is absent.
#[test]
fn measure_digests_build_inputs_naming_every_input_and_marks_others_stale() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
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
        let step = measured(&lane, &install, &script, &[]);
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
    let step = measured(&lane, &install, &script, &[]);
    let line = "\nBuild inputs: unrecorded\n";
    assert!(step.stdout.contains(line), "{}", step.stdout);
    let none: Vec<OsString> = Vec::new();
    let left = entries(&lane.path("tmp"));
    assert_eq!(left, none, "measure left an entry in its TMPDIR");
}

/// `measure` prints `Patches: ` followed by the digest of the `sha256sum` listing in the C locale's
/// name order. `measure` exits with status 1 and empty stdout if any listed patch is not a regular
/// file.
#[test]
fn measure_refuses_a_patch_set_with_a_patch_that_fails_to_hash() {
    let lane = Lane::new();
    let install = lane.path("install");
    stand_in_install(&lane, &install, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let patches = krate.join("native/patches");
    written(&patches.join("0002-readable.patch"), PATCH);
    let script = krate.join("native/install.sh");
    let step = measured(&lane, &install, &script, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let readable = ("0002-readable.patch", PATCH);
    let line = format!("Patches: {}\n", set_digest(&[readable]));
    assert!(step.stdout.starts_with(&line), "{}", step.stdout);
    let step = measured(&lane, &install, &script, &[("CDPATH", ".")]);
    assert_eq!(step.code, Some(0), "an inherited CDPATH: {}", step.stderr);
    let same = step.stdout.starts_with(&line);
    assert!(same, "an inherited CDPATH: {}", step.stdout);
    let physical = fs::canonicalize(&krate)
        .unwrap_or_else(|error| panic!("{}: {error}", krate.display()))
        .join("native/patches");
    let unread = format!(
        "install.sh: reading the patch set under {} failed",
        physical.display()
    );
    let unhashed = |name: &str, row: &str| {
        let step = measured(&lane, &install, &script, &[]);
        assert_eq!(step.code, Some(1), "{row}: {}", step.stdout);
        assert_eq!(step.stdout, "", "{row}");
        let reason = format!(
            "native-install: {}/{name} cannot be hashed: ",
            physical.display()
        );
        assert!(step.stderr.contains(&reason), "{row}: {}", step.stderr);
        assert!(step.stderr.contains(&unread), "{row}: {}", step.stderr);
        step.stderr
    };
    for name in ["0001-entry.patch", "0003-entry.patch"] {
        let entry = patches.join(name);
        for fifo in [false, true] {
            match fifo {
                true => drop(ran("mkfifo", &[entry.as_os_str()], None)),
                false => made(&entry),
            }
            let row = format!("{name} {fifo}");
            let stderr = unhashed(name, &row);
            let reason = "the entry is no regular file";
            assert!(stderr.contains(reason), "{row}: {stderr}");
            let gone = match fifo {
                true => fs::remove_file(&entry),
                false => fs::remove_dir(&entry),
            };
            gone.unwrap_or_else(|error| panic!("{}: {error}", entry.display()));
        }
    }
    let link = patches.join("0001-link.patch");
    linked(Path::new("absent"), &link);
    unhashed("0001-link.patch", "a link to no entry");
    fs::remove_file(&link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
    let spaced = ["-extra.patch", "0004 spaced.patch"];
    for name in spaced {
        written(&patches.join(name), name);
    }
    let step = measured(&lane, &install, &script, &[("LC_ALL", "en_US.UTF-8")]);
    assert_eq!(step.code, Some(0), "named patches: {}", step.stderr);
    let ordered = [(spaced[0], spaced[0]), readable, (spaced[1], spaced[1])];
    let line = format!("Patches: {}\n", set_digest(&ordered));
    assert!(step.stdout.starts_with(&line), "{}", step.stdout);
    removed(&patches);
    for (name, layout) in [("absent", None), ("a file", Some(PATCH))] {
        if let Some(contents) = layout {
            written(&patches, contents);
        }
        let step = measured(&lane, &install, &script, &[]);
        assert_eq!(step.code, Some(1), "{name}: {}", step.stdout);
        assert_eq!(step.stdout, "", "{name}");
        let reason = format!("native-install: {} cannot be listed: ", physical.display());
        assert!(step.stderr.contains(&reason), "{name}: {}", step.stderr);
        assert!(step.stderr.contains(&unread), "{name}: {}", step.stderr);
    }
}

/// The flags the relocatable `pkg-config` prints behind an install's include root: the forced
/// include the pinned DPDK's metadata names, and a core the host's `cc` reads, since the digest
/// script hands the flags to `cc -M`.
const RELOCATABLE_FLAGS: &str = "-include rte_config.h -march=native";

/// `source` is the `Source` line [`relocatable_install`] writes into an install's `build.txt`:
/// the line `install.sh record` requires, which names the commits the install script pins.
fn source() -> String {
    let (spdk, dpdk) = (script_pin("SPDK_COMMIT"), script_pin("DPDK_COMMIT"));
    format!("Source: SPDK {spdk} DPDK {dpdk}\n")
}

/// The `native/bindings.h` of a scratch crate that holds the checkout's digest script. With the
/// forced `rte_config.h` of [`RELOCATABLE_FLAGS`], the digest's header set of a relocatable
/// install is [`HEADERS`].
const BINDINGS: &str = "#include <spdk/version.h>\n";

/// The digest's header set of a relocatable install, each as its path below the include root,
/// in the byte order of those paths.
const HEADERS: [&str; 3] = ["rte_build_config.h", "rte_config.h", "spdk/version.h"];

/// `build_config` is the text of a relocatable install's `rte_build_config.h`: `RTE_MACHINE`,
/// which `measure` reads, the one line of the pinned DPDK's installed header that holds the
/// install's prefix, `RTE_EAL_PMD_PATH`, and then `rest`.
fn build_config(prefix: &str, rest: &str) -> String {
    format!(
        "#define RTE_MACHINE stub\n#define RTE_EAL_PMD_PATH \"{prefix}/lib/dpdk/pmds-25.1\"\n{rest}"
    )
}

/// `shown` is `install` as text. It panics unless that path is a shell word that needs no
/// quoting, since each stand-in `pkg-config` prints it bare.
fn shown(install: &Path) -> String {
    let shown = install.display().to_string();
    assert_eq!(
        shell_word(install),
        shown,
        "a stand-in pkg-config prints this install path unquoted, and the reader both scripts ask through ends a word at a space and refuses any other white space"
    );
    shown
}

/// `relocatable_pkg_config` writes `pkg-config` into the lane's `bin/`. It answers four queries
/// for the install whose `lib/pkgconfig` `PKG_CONFIG_LIBDIR` names: the include root, which is
/// what [`stated`] wrote as `root` or, where it wrote none, `<install>/include`, the
/// flags that open with that root and end with what it wrote as `flag`
/// where it wrote one, the static libraries of libdpdk, and as the
/// DPDK prefix what it wrote as `prefix`, or the install's path where it wrote
/// none. It exits 1 on every other query. The reader starts the stand-in without its caller's
/// variables, so a case states each of the three in a file beside it.
fn relocatable_pkg_config(lane: &Lane) {
    let stub = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "install=${{PKG_CONFIG_LIBDIR%/lib/pkgconfig}}\n",
            "root=$(cat \"$0.root\" 2> /dev/null) || root=$install/include\n",
            "prefix=$(cat \"$0.prefix\" 2> /dev/null) || prefix=$install\n",
            "flag=$(cat \"$0.flag\" 2> /dev/null) || flag=\n",
            "case \" $* \" in\n",
            "  *' --variable=prefix libdpdk '*) echo \"$prefix\" ;;\n",
            "  *' --variable=includedir libdpdk '*) echo \"$root\" ;;\n",
            "  *' --cflags '*) echo \"-I$root {flags}${{flag:+ $flag}}\" ;;\n",
            "  *' --static --libs libdpdk '*) echo \"-L$install/lib -l:librte_eal.a -lm\" ;;\n",
            "  *) exit 1 ;;\nesac\n",
        ),
        flags = RELOCATABLE_FLAGS,
    );
    executable(&lane.bin().join("pkg-config"), &stub);
}

/// `stated` states `value` to the relocatable `pkg-config` of `lane` as its `name`, one of
/// `root`, `prefix` and `flag`, and takes the statement back where `value` is `None`.
fn stated(lane: &Lane, name: &str, value: Option<&str>) {
    let file = lane.bin().join(format!("pkg-config.{name}"));
    match value {
        Some(value) => written(&file, value),
        None => fs::remove_file(&file)
            .or_else(|error| match error.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(error),
            })
            .unwrap_or_else(|error| panic!("{}: {error}", file.display())),
    }
}

/// `relocatable_install` builds a stand-in install at `install` that the scratch crate's
/// `install.sh record` reads as a controlled build: the files of [`stand_in_install`], an
/// `rte_config.h` that includes `rte_build_config.h` as the installed one does, `config` as
/// `rte_build_config.h`, the build inputs, and a `build.txt` of [`source`] and the install's own
/// measurement.
fn relocatable_install(lane: &Lane, krate: &Path, install: &Path, config: &str) {
    shown(install);
    stand_in_install(lane, install, &ARCHIVES);
    let root = install.join("include");
    written(
        &root.join("rte_config.h"),
        "#include <rte_build_config.h>\n",
    );
    written(&root.join("rte_build_config.h"), config);
    recorded_inputs(install);
    let measure = lineage_of(lane, install, &krate.join("native/install.sh"));
    written(
        &install.join("share/spdk-sys/build.txt"),
        format!("{}{measure}", source()),
    );
}

/// `digest_crate` is [`bare_crate`] with a copy of the checkout's digest script and [`BINDINGS`]
/// as `native/bindings.h`.
fn digest_crate(lane: &Lane) -> PathBuf {
    let krate = bare_crate(lane);
    copied(&top().join(DIGEST), &krate.join("native/header-digest.sh"));
    written(&krate.join("native/bindings.h"), BINDINGS);
    krate
}

/// `raw_digest_crate` is [`digest_crate`] with a planted defect: the checkout's digest script
/// stands as `native/raw-digest.sh`, and `native/header-digest.sh` drops the option `--prefixes`
/// with its two prefixes and hands every other word to it, so each digest is of the raw bytes.
fn raw_digest_crate(lane: &Lane) -> PathBuf {
    let krate = digest_crate(lane);
    copied(&top().join(DIGEST), &krate.join("native/raw-digest.sh"));
    let planted = concat!(
        "#!/usr/bin/env bash\n[ \"$1\" != --prefixes ] || shift 3\n",
        "exec \"$(dirname \"$0\")/raw-digest.sh\" \"$@\"\n",
    );
    executable(&krate.join("native/header-digest.sh"), planted);
    krate
}

/// `digested` starts the scratch crate's digest script over `install` with the flags the
/// relocatable `pkg-config` prints for it, behind `--prefixes` and the two prefixes where
/// `prefixes` is `Some`.
fn digested(lane: &Lane, krate: &Path, prefixes: Option<[&str; 2]>, install: &Path) -> Run {
    let root = install.join("include");
    let mut command = lane.command("bash");
    command.arg(krate.join("native/header-digest.sh"));
    if let Some(prefixes) = prefixes {
        command.arg("--prefixes").args(prefixes);
    }
    command
        .arg(&root)
        .arg(format!("-I{}", root.display()))
        .args(RELOCATABLE_FLAGS.split(' '));
    lane.run(command)
}

/// `digest` is the digest [`digested`] prints. It panics unless the script exits 0 and prints 64
/// hexadecimal digits.
#[track_caller]
fn digest(lane: &Lane, krate: &Path, prefixes: Option<[&str; 2]>, install: &Path) -> String {
    let step = digested(lane, krate, prefixes, install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let digest = step.stdout.trim_end().to_owned();
    let hexadecimal = digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
    assert!(hexadecimal, "the digest script printed {:?}", step.stdout);
    digest
}

/// `relocatable_head` is the head of a relocatable install's record taken at the include root
/// `root` with the header digest `digest`.
fn relocatable_head(machine: &str, root: &str, digest: &str) -> String {
    format!(
        "Target: {machine}-unknown-linux-gnu. Flags: -I{root} {RELOCATABLE_FLAGS} -Inative\n\
         Header digest: {digest}\nOutput: 0123456789abcdef\n"
    )
}

/// `record_command` is the scratch crate's `install.sh record` over `install`, as a command of
/// the lane's environment.
fn record_command(lane: &Lane, krate: &Path, install: &Path) -> Command {
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/install.sh"))
        .arg("record")
        .arg(install);
    command
}

/// `recorded` runs [`record_command`] over `install`, with `prefix` [`stated`] as the DPDK prefix
/// where it is `Some` and no prefix stated where it is `None`.
fn recorded(lane: &Lane, krate: &Path, install: &Path, prefix: Option<&str>) -> Run {
    stated(lane, "prefix", prefix);
    lane.run(record_command(lane, krate, install))
}

/// Two relocatable installs of one lane whose headers differ in the prefix each
/// `rte_build_config.h` names and in nothing else, and the record taken of the first.
struct Relocated {
    krate: PathBuf,
    record: PathBuf,
    /// The record's head: the first install's target line and `digest`.
    head: String,
    /// The raw digest of the first install's headers.
    digest: String,
    first: PathBuf,
    second: PathBuf,
}

/// `relocated` builds the two installs of a [`Relocated`] under `first` and `second` of the lane
/// and takes the record's head from the first, by the digest script's call without prefixes. It
/// panics unless that digest is the one [`summed`] computes from the first's files, so each case
/// that builds on the pair compares against a value the files give. It writes no record file.
fn relocated(lane: &Lane, krate: PathBuf) -> Relocated {
    relocatable_pkg_config(lane);
    let (first, second) = (lane.path("first"), lane.path("second"));
    for install in [&first, &second] {
        let config = build_config(&shown(install), "#define RTE_CACHE_LINE_SIZE 64\n");
        relocatable_install(lane, &krate, install, &config);
    }
    let machine = machine();
    let digest = digest(lane, &krate, None, &first);
    assert_eq!(
        digest,
        summed(&first, None),
        "the script's raw digest of the first install is not the one its files give"
    );
    let root = shown(&first.join("include"));
    let head = relocatable_head(&machine, &root, &digest);
    let record = krate.join(format!(
        "src/generated/installs/{machine}-unknown-linux-gnu-native"
    ));
    Relocated {
        krate,
        record,
        head,
        digest,
        first,
        second,
    }
}

impl Relocated {
    /// `records_at_both_prefixes` runs `install.sh record` over the first install and then over
    /// the second, each against the first's record without a lineage. It panics unless each run
    /// exits 0 and leaves the record equal to its head followed by `source()` and
    /// `inputs_of(&build)`, where `build` contains that install's `build.txt`.
    fn records_at_both_prefixes(&self, lane: &Lane) {
        let installs = [
            (&self.first, "the record's own prefix"),
            (&self.second, "the second prefix"),
        ];
        for (install, place) in installs {
            written(&self.record, &self.head);
            let step = recorded(lane, &self.krate, install, None);
            assert_eq!(
                step.code,
                Some(0),
                "install.sh record refused the install at {place}: {}",
                step.stderr
            );
            let build = read(&install.join("share/spdk-sys/build.txt"));
            let lineage = format!("{}{}", source(), inputs_of(&build));
            assert_eq!(read(&self.record), format!("{}{lineage}", self.head));
        }
    }
}

/// Two installs whose headers differ in their prefix alone have one header digest. The raw bytes
/// of the two digest otherwise, since each `rte_build_config.h` names its own prefix.
/// `install.sh record` accepts each of them against the record taken at the first prefix and
/// writes that install's lineage, and the digest script prints the record's digest for the second
/// install where the call names the second's prefix as the install's and the first's as the
/// record's.
#[test]
fn two_installs_that_differ_in_their_prefix_alone_digest_alike_and_record() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    assert_eq!(pair.digest, summed(&pair.first, None));
    let raw = digest(&lane, &pair.krate, None, &pair.second);
    assert_eq!(raw, summed(&pair.second, None));
    assert_ne!(
        raw, pair.digest,
        "the two installs' raw headers digest alike, so they name no prefix"
    );
    pair.records_at_both_prefixes(&lane);
    let (first, second) = (shown(&pair.first), shown(&pair.second));
    let alike = digest(&lane, &pair.krate, Some([&second, &first]), &pair.second);
    assert_eq!(
        alike, pair.digest,
        "the second install digests otherwise with the first's prefix as the record's"
    );
}

/// The control of the case above. The planted defect is [`raw_digest_crate`]: the digest script
/// leaves the replacement out and hashes the raw bytes of each install. `install.sh record` then
/// refuses the install at the second prefix, and the assertion of
/// [`Relocated::records_at_both_prefixes`] on that run's exit fails behind the run at the
/// record's own prefix, which passes.
#[test]
#[should_panic(expected = "install.sh record refused the install at the second prefix")]
fn negative_control_a_digest_of_the_raw_bytes_is_refused_at_the_second_prefix() {
    let lane = Lane::new();
    relocated(&lane, raw_digest_crate(&lane)).records_at_both_prefixes(&lane);
}

/// `summed` is the digest the script's header states, taken here from the files of `install`:
/// the SHA-256 of each header of [`HEADERS`] as its path, a NUL byte and its bytes. Where
/// `prefixes` is `Some`, each occurrence of a double quote, the first prefix and a slash in a
/// header's bytes stands as a double quote, the second prefix and a slash.
fn summed(install: &Path, prefixes: Option<[&str; 2]>) -> String {
    let mut stream = Vec::new();
    for name in HEADERS {
        let text = read(&install.join("include").join(name));
        let text = match prefixes {
            Some([from, to]) => text.replace(&format!("\"{from}/"), &format!("\"{to}/")),
            None => text,
        };
        stream.extend_from_slice(name.as_bytes());
        stream.push(0);
        stream.extend_from_slice(text.as_bytes());
    }
    hexdigest(&stream)
}

/// An install at its record's own prefix digests as its raw bytes do. The call without prefixes
/// prints the SHA-256 of the name records and the raw bytes, computed here from the files, and
/// the call that names the install's prefix as both prefixes prints the same value. A second
/// header that names the prefix holds a NUL byte and ends without a line feed, so a filter that
/// drops the one or adds the other changes the digest of the call that replaces the prefix. A
/// call that names as the install's a prefix no header holds, a directory beside the install in
/// the lane, prints the raw digest too.
#[test]
fn an_install_at_its_record_s_prefix_digests_as_its_raw_bytes() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let prefix = shown(&install);
    relocatable_install(&lane, &krate, &install, &build_config(&prefix, ""));
    let noted = format!("/* \0 */\n#define SPDK_SHARE \"{prefix}/share\"");
    written(&install.join("include/spdk/version.h"), noted);
    let raw = digest(&lane, &krate, None, &install);
    assert_eq!(raw, summed(&install, None));
    let own = digest(&lane, &krate, Some([&prefix, &prefix]), &install);
    assert_eq!(own, raw);
    let moved = digest(&lane, &krate, Some([&prefix, "/usr/local"]), &install);
    assert_eq!(moved, summed(&install, Some([&prefix, "/usr/local"])));
    assert_ne!(moved, raw, "the header names the install's prefix");
    let beside = shown(&lane.path("absent"));
    let absent = digest(&lane, &krate, Some([&beside, "/usr/local"]), &install);
    assert_eq!(
        absent, raw,
        "a header names a prefix that is not the install's"
    );
}

/// A prefix is replaced as the bytes it holds, and only behind a double quote and ahead of a
/// slash. The first install's prefix holds `.` and `+`. Its `rte_build_config.h` also holds four
/// quoted paths that a wider reading of the prefix would match, one with another byte in the
/// place of `.`, one with the byte ahead of `+` repeated, one with the prefix as the leading
/// part of a longer name and one that is the prefix in upper case, and the prefix with no quote
/// ahead of it. A twin at another prefix
/// holds those five lines byte for byte and names its own prefix on `RTE_EAL_PMD_PATH`.
/// Digested with the twin's prefix as the record's, the first has the twin's raw digest, so the
/// five lines stayed as they were. The second row puts every byte that `sed` reads as syntax into
/// both prefixes, and the script prints the digest computed here. The third row's prefixes hold a
/// space, and the install's a tab, at which an unquoted word of the shell falls apart, and the
/// record's is `/* `, whose lead matches the install's where one is read as a pattern for the
/// other: the script prints the digest computed here, in which the install's lead is replaced.
/// The last row hands the script the twin through a link whose name holds a bracket expression,
/// `br[a]cket`, as its include root and as the install's prefix, which the twin's
/// `rte_build_config.h` then names. A shell pattern reads `[a]` as the one byte `a`, and a second
/// link, `bracket`, names the first install, whose headers hold other bytes. A script
/// that read a listed header's path as a pattern, where it cuts the name record from that path or
/// tells whether the header holds the lead, would keep the whole path as the record or leave the
/// header's bytes as they are, and one that handed such a path to a command unquoted would read
/// the first install's header in its place. The script prints the two digests computed here, of
/// the raw bytes and with the link's prefix replaced by the first's.
#[test]
fn a_prefix_is_replaced_as_the_bytes_it_holds_and_only_behind_a_quote() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let (dotted, twin) = (lane.path("opt.d/spdk+dpdk"), lane.path("first"));
    let (prefix, record) = (shown(&dotted), shown(&twin));
    let decoys = format!(
        "#define AS_ANY_BYTE \"{0}/optXd/spdk+dpdk/lib\"\n\
         #define AS_A_REPEAT \"{0}/opt.d/spdkkdpdk/lib\"\n\
         #define AS_A_LEADING_PART \"{prefix}-asan/lib\"\n\
         #define AS_ANOTHER_CASE \"{1}/lib\"\n/* {prefix}/include */\n",
        lane.dir().display(),
        prefix.to_uppercase()
    );
    for install in [&dotted, &twin] {
        let config = build_config(&shown(install), &decoys);
        relocatable_install(&lane, &krate, install, &config);
    }
    let moved = digest(&lane, &krate, Some([&prefix, &record]), &dotted);
    assert_eq!(moved, digest(&lane, &krate, None, &twin));
    assert_eq!(moved, summed(&dotted, Some([&prefix, &record])));
    assert_ne!(moved, digest(&lane, &krate, None, &dotted));
    let (from, to) = ("/o.p*t/[x]/^a$/b\\c&d|e", "/r&\\1/x\\");
    let text = format!(
        "#define HELD \"{from}/lib\" \"{from}/\"\n\
         #define AS_ANY_BYTE \"/oXp*t/[x]/^a$/b\\c&d|e/lib\"\n\
         #define AS_A_LEADING_PART \"{from}x/lib\"\n/* {from}/include */\n"
    );
    written(&twin.join("include/spdk/version.h"), text);
    let swapped = digest(&lane, &krate, Some([from, to]), &twin);
    assert_eq!(swapped, summed(&twin, Some([from, to])));
    assert_ne!(swapped, digest(&lane, &krate, None, &twin));
    let (from, to) = ("/s p\tace ", "/* ");
    let text = format!("#define HELD \"{from}/lib\"\n");
    written(&twin.join("include/spdk/version.h"), text);
    let spaced = digest(&lane, &krate, Some([from, to]), &twin);
    assert_eq!(spaced, summed(&twin, Some([from, to])));
    assert_ne!(spaced, digest(&lane, &krate, None, &twin));
    let bracketed = lane.path("br[a]cket");
    linked(&twin, &bracketed);
    linked(&dotted, &lane.path("bracket"));
    let named = bracketed.display().to_string();
    written(
        &twin.join("include/rte_build_config.h"),
        build_config(&named, ""),
    );
    let raw = digest(&lane, &krate, None, &bracketed);
    assert_eq!(raw, summed(&bracketed, None));
    let moved = digest(&lane, &krate, Some([&named, &prefix]), &bracketed);
    assert_eq!(moved, summed(&bracketed, Some([&named, &prefix])));
    assert_ne!(moved, raw, "the header names no prefix");
}

/// The digest's header set is the files `cc` lists under the include root, and the root is
/// compared as the bytes it holds, from the first byte of a path and up to a slash. The install's
/// include root holds a `.`, and its `spdk/version.h` includes three headers outside that root:
/// one under a directory whose path differs from the include root in the byte at that `.` alone,
/// one under the install's `include-x`, whose path opens with the root's bytes and no slash
/// behind them, and one under a directory of the lane whose path ends in the whole include root.
/// `cc` lists each of the three: the script prints for each, with its directory as the include
/// root, the digest of that one header. A script that read the root as a pattern, without its
/// slash or anywhere in a path would hash one of them with the install's. With the install's
/// forced `rte_config.h` among the flags, the script refuses each of the three directories as
/// the include root, since `cc` lists the forced include under the install's root, beside it.
/// The other way round, with the install's root as the include root, each of the three headers
/// forced in by its path is refused by row L6 as a forced include outside the root, which a
/// comparison of the root without its slash, as a pattern or anywhere in a path would pass.
/// The script prints the
/// digest computed here from the install's own three headers, and with the prefix of a twin that
/// includes the same headers as the record's, the twin's raw digest. Where `cc` lists no file
/// under the include root, the script exits 1 and prints no digest.
#[test]
fn a_header_beside_an_include_root_with_a_dot_stays_out_of_the_digest() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let (install, twin) = (lane.path("opt.d/spdk"), lane.path("first"));
    let root = install.join("include");
    let deep = format!("{}{}", shown(&lane.path("deep")), shown(&root));
    let outside = [
        lane.path("optXd/spdk/include").join("beside.h"),
        install.join("include-x/sibling.h"),
        Path::new(&deep).join("deep.h"),
    ];
    for header in &outside {
        made(header.parent().expect("a header stands in a directory"));
        written(header, "#define OUTSIDE 1\n");
    }
    made(&twin.join("include-x"));
    written(&twin.join("include-x/sibling.h"), "#define OUTSIDE 1\n");
    for install in [&install, &twin] {
        let prefix = shown(install);
        let including = format!(
            "#include \"{}\"\n#include \"{prefix}/include-x/sibling.h\"\n#include \"{}\"\n",
            shown(&outside[0]),
            shown(&outside[2])
        );
        relocatable_install(&lane, &krate, install, &build_config(&prefix, ""));
        written(&install.join("include/spdk/version.h"), &including);
    }
    let listed_under = |directory: &Path, flags: &str| {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(directory)
            .arg(format!("-I{}", root.display()))
            .args(flags.split(' '));
        lane.run(command)
    };
    for header in &outside {
        let beside = header.parent().expect("a header stands in a directory");
        let step = listed_under(beside, "-march=native");
        assert_eq!(step.code, Some(0), "{}", step.stderr);
        let name = header.file_name().expect("a header has a name");
        let mut stream = name.as_bytes().to_vec();
        stream.push(0);
        stream.extend_from_slice(read(header).as_bytes());
        let alone = format!("{}\n", hexdigest(&stream));
        assert_eq!(step.stdout, alone, "cc does not list {}", header.display());
        let step = listed_under(beside, RELOCATABLE_FLAGS);
        let forced = format!(
            "cc lists the forced include rte_config.h as {}/rte_config.h, outside the include root (row L6 ",
            shown(&root)
        );
        refused(&step, &forced);
        assert_eq!(step.stdout, "", "{}", step.stderr);
    }
    for header in &outside {
        let forcing = format!("-march=native -include {}", shown(header));
        let step = listed_under(&root, &forcing);
        let forced = format!(
            "cc lists the forced include {0} as {0}, outside the include root (row L6 ",
            shown(header)
        );
        refused(&step, &forced);
        assert_eq!(step.stdout, "", "{}", step.stderr);
    }
    let listed = digest(&lane, &krate, None, &install);
    assert_eq!(listed, summed(&install, None));
    let prefixes = [shown(&install), shown(&twin)];
    let moved = digest(&lane, &krate, Some([&prefixes[0], &prefixes[1]]), &install);
    assert_eq!(moved, digest(&lane, &krate, None, &twin));
    let empty = lane.path("empty");
    made(&empty);
    let step = listed_under(&empty, "-march=native");
    let physical =
        fs::canonicalize(&empty).unwrap_or_else(|error| panic!("{}: {error}", empty.display()));
    refused(
        &step,
        &format!(
            "the compiler names no header of native/bindings.h under {} or {}\n",
            shown(&empty),
            physical.display()
        ),
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
}

/// The digest script refuses a listing in which `cc` escapes a name, since a listing split at its
/// spaces loses such a name. `cc` writes a space, a tab or a `#` in a name behind a backslash and
/// a dollar sign twice. In the first row the install's `spdk/version.h` includes `mode flags.h`,
/// and a file `mode` stands beside that header in the include root: `cc` lists the header as
/// `mode\ flags.h`, and a script that split the listing at that space would hash the file `mode`
/// in the header's place and print a digest that no change of the header moves. In the second
/// row the header is `mode$flags.h`, listed as `mode$$flags.h`, and a file of that doubled name
/// stands beside it. In the third the header's name ends in a backslash of its own, `tail.h\`:
/// it is the last name of the listing, so its backslash ends the last line, where a script that
/// read it as the end of a line that goes on would hash the file `tail.h` beside it. In the
/// fourth the header is `ha#sh.h`, listed as `ha\#sh.h`. In each row the script exits 1, prints
/// no digest and names the header as `cc` lists it, without the two prefixes and with them. The
/// last four runs hand the script an include root that itself holds such a byte: the install
/// under a second name of the lane with a space, a backslash, a dollar sign or a `#` in it. `cc`
/// then lists every header of the root with that byte, and the script refuses the listing by a
/// name under the root as `cc` writes it.
#[test]
fn a_listed_header_whose_name_cc_escapes_is_refused_and_no_file_of_another_name_is_hashed() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let prefix = shown(&install);
    relocatable_install(&lane, &krate, &install, &build_config(&prefix, ""));
    let root = install.join("include");
    let rows = [
        ("mode flags.h", "mode", "mode\\ flags.h"),
        ("mode$flags.h", "mode$$flags.h", "mode$$flags.h"),
        ("tail.h\\", "tail.h", "tail.h\\"),
        ("ha#sh.h", "ha", "ha\\#sh.h"),
    ];
    for (header, beside, listed) in rows {
        written(
            &root.join("spdk/version.h"),
            format!("#include <{header}>\n"),
        );
        written(&root.join(header), "#define MODE 1\n");
        written(&root.join(beside), "#define MODE 2\n");
        let reason = format!(
            "holds a space, a tab, a number sign, a backslash or a dollar sign, which the digest does not read: {prefix}/include/{listed} (row L5 of the table of the listing in crates/spdk-sys/native/header-digest.sh)\n"
        );
        for prefixes in [None, Some([prefix.as_str(), "/usr/local"])] {
            let step = digested(&lane, &krate, prefixes, &install);
            refused(&step, &reason);
            assert_eq!(step.stdout, "", "{header}: {}", step.stderr);
        }
    }
    written(&root.join("spdk/version.h"), "#define PLAIN 1\n");
    let named = [
        ("ro ot", "ro\\ ot"),
        ("ro\\ot", "ro\\ot"),
        ("ro$ot", "ro$$ot"),
        ("ro#ot", "ro\\#ot"),
    ];
    for (name, listed) in named {
        let link = lane.path(name);
        symlink(&install, &link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
        let root = link.join("include");
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(&root)
            .arg(format!("-I{}", root.display()))
            .args(RELOCATABLE_FLAGS.split(' '));
        let step = lane.run(command);
        let reason = format!(
            "which the digest does not read: {}/{listed}/include/",
            shown(lane.dir())
        );
        refused(&step, &reason);
        assert_eq!(step.stdout, "", "{name}: {}", step.stderr);
    }
}

/// The install of this case differs from a record's in one define outside the quoted lead of
/// its prefix, so its stream of names and bytes is another and it keeps another digest. The
/// third install holds the first's headers at a prefix of its own with one further define
/// changed. Digested with the first's prefix as the record's it has another digest than the
/// record, the one computed here from its files, and `install.sh record` refuses it, names both
/// digests and leaves the record's bytes as they were.
#[test]
fn an_install_that_differs_in_one_further_define_digests_otherwise_and_is_refused() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let third = lane.path("third");
    let (first, prefix) = (shown(&pair.first), shown(&third));
    let config = build_config(&prefix, "#define RTE_CACHE_LINE_SIZE 128\n");
    relocatable_install(&lane, &pair.krate, &third, &config);
    let other = digest(&lane, &pair.krate, Some([&prefix, &first]), &third);
    assert_eq!(other, summed(&third, Some([&prefix, &first])));
    assert_ne!(other, pair.digest);
    written(&pair.record, &pair.head);
    let step = recorded(&lane, &pair.krate, &third, None);
    let reason = format!(
        "records headers with digest {}, and this install's headers digest {other};",
        pair.digest
    );
    refused(&step, &reason);
    let kept = read(&pair.record);
    assert_eq!(kept, pair.head, "the refusal changed the record");
}

/// The replacement rewrites every quoted path under the install's prefix, a fixed one too, so an
/// install whose prefix is also the lead of a path that its headers hold as a fixed literal is
/// refused against a record taken at another prefix. Both installs of the pair hold one fixed
/// path under the second's prefix, byte for byte, as the installed `rte_vfio.h` holds
/// `"/dev/vfio/vfio"` at every prefix, so the two differ in their prefix alone. The second's
/// digest with its prefix replaced by the first's is the one computed here, in which the fixed
/// path stands under the first's prefix, and is not the record's; `install.sh record` refuses the
/// second, names both digests and leaves the record's bytes.
#[test]
fn a_fixed_path_under_an_install_s_prefix_is_rewritten_and_the_install_refused() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let (first, second) = (shown(&pair.first), shown(&pair.second));
    let fixed = format!("#define VFIO_CONTAINER_PATH \"{second}/vfio/vfio\"\n");
    for (install, prefix) in [(&pair.first, &first), (&pair.second, &second)] {
        let config = install.join("include/rte_build_config.h");
        written(&config, build_config(prefix, &fixed));
    }
    let record = digest(&lane, &pair.krate, None, &pair.first);
    assert_eq!(record, summed(&pair.first, None));
    let taken = digest(&lane, &pair.krate, Some([&second, &first]), &pair.second);
    assert_eq!(taken, summed(&pair.second, Some([&second, &first])));
    assert_ne!(
        taken, record,
        "the fixed path stayed under the second's prefix"
    );
    let head = relocatable_head(&machine(), &format!("{first}/include"), &record);
    written(&pair.record, &head);
    let step = recorded(&lane, &pair.krate, &pair.second, None);
    let reason =
        format!("records headers with digest {record}, and this install's headers digest {taken};");
    refused(&step, &reason);
    assert_eq!(read(&pair.record), head, "the refusal changed the record");
}

/// The other outcome of a fixed path under a prefix. Against a record taken at a prefix that
/// leads a path its headers hold as a fixed literal, an install that holds that path under the
/// install's own prefix has the record's digest. The first install's `rte_build_config.h` holds
/// one fixed path under the first's prefix and the second's holds it under the second's, so the
/// two differ in a fixed path as well as in the line that names the prefix, and their raw bytes
/// digest otherwise. The replacement reads both lines at the record's prefix: the second's
/// digest with its prefix replaced by the first's is the first's raw digest, computed here from
/// the first's files, and `install.sh record` accepts the second against the record taken at the
/// first and writes the second's lineage. The header check does not tell this install from one
/// that differs in its prefix alone.
#[test]
fn a_fixed_path_that_moved_with_an_install_s_prefix_digests_as_the_record_and_is_accepted() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let (first, second) = (shown(&pair.first), shown(&pair.second));
    for (install, prefix) in [(&pair.first, &first), (&pair.second, &second)] {
        let fixed = format!("#define VFIO_CONTAINER_PATH \"{prefix}/vfio/vfio\"\n");
        let config = install.join("include/rte_build_config.h");
        written(&config, build_config(prefix, &fixed));
    }
    let record = summed(&pair.first, None);
    assert_eq!(digest(&lane, &pair.krate, None, &pair.first), record);
    let raw = digest(&lane, &pair.krate, None, &pair.second);
    assert_eq!(raw, summed(&pair.second, None));
    assert_ne!(raw, record, "the two installs hold one fixed path");
    let taken = digest(&lane, &pair.krate, Some([&second, &first]), &pair.second);
    assert_eq!(
        taken, record,
        "the fixed path stayed under the second's prefix"
    );
    let head = relocatable_head(&machine(), &format!("{first}/include"), &record);
    written(&pair.record, &head);
    let step = recorded(&lane, &pair.krate, &pair.second, None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let build = read(&pair.second.join("share/spdk-sys/build.txt"));
    let lineage = format!("{}{}", source(), inputs_of(&build));
    assert_eq!(read(&pair.record), format!("{head}{lineage}"));
}

/// `install.sh record` takes the digest with the install's prefix replaced by the record's where
/// each of the two include roots is its prefix and `/include`, and of the raw bytes otherwise.
/// Each row names a record's include root, the prefix the install's DPDK metadata names, `None`
/// for the install's own path, and the record's prefix where the two give prefixes. The install
/// is the second of the pair, and its `rte_build_config.h` names the row's prefix without the
/// space that ends it, so a digest taken with that prefix replaced is the first's and differs
/// from the raw one. Where the row gives prefixes the install's digest is the one computed here
/// from its files with that prefix replaced by the record's, and where it gives none, its raw
/// digest: `record` accepts the record that holds that value and refuses the one that holds the
/// other, naming that value as the install's. A record's prefix is its root without the final
/// `/include` and nothing else: the second row's root holds `/include` twice, the first's include
/// root, `/spdk` and `/include`, and its prefix is the whole path ahead of the last, where a cut
/// at the first would give the first's prefix and the first's digest. The third row's root holds
/// `-I` inside a name, so a root cut behind the last `-I` of its token would lose its lead, and
/// the fourth's holds a `*` in the place of a name, which stands for itself: handed on unquoted
/// it would become the paths of the lane it matches. The rows that give none: a
/// record's root whose last name only ends in `include` or that ends in a slash, and an install
/// whose metadata names a directory beside its include root, its own with a slash behind it, the
/// directory above it, or that directory and `/*`, which matches the install's path as a pattern
/// and is another path by its bytes. A prefix printed with a space behind it is the install's
/// own: a space parts an answer's words and is no byte of one, so the row gives the prefixes of
/// the first row. A prefix printed as an empty line holds no word, and `record` stops at the
/// line of the tool's word `answer`, which names the query.
#[test]
fn an_include_root_that_gives_no_prefix_is_compared_by_its_raw_digest() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let machine = machine();
    let (first, second) = (shown(&pair.first), shown(&pair.second));
    let root = format!("{first}/include");
    let (within, ended, aside, slashed, above, padded) = (
        format!("{root}/spdk"),
        format!("{root}/"),
        format!("{second}/usr"),
        format!("{second}/"),
        shown(lane.dir()),
        format!("{second} "),
    );
    let (dashed, starred) = (format!("{first}-Inc"), format!("{above}/*"));
    let roots = [&within, &dashed, &starred].map(|prefix| format!("{prefix}/include"));
    let rows: [(&str, Option<&str>, Option<&str>); 11] = [
        (&root, None, Some(&first)),
        (&roots[0], None, Some(&within)),
        (&roots[1], None, Some(&dashed)),
        (&roots[2], None, Some(&starred)),
        ("/elsewhere/xinclude", None, None),
        (&ended, None, None),
        (&root, Some(&aside), None),
        (&root, Some(&slashed), None),
        (&root, Some(&above), None),
        (&root, Some(&starred), None),
        (&root, Some(&padded), Some(&first)),
    ];
    let config = pair.second.join("include/rte_build_config.h");
    for (root, prefix, gives) in rows {
        let row = format!("the record root {root} and the install prefix {prefix:?}");
        let named = prefix.map_or(second.as_str(), str::trim_end);
        written(
            &config,
            build_config(named, "#define RTE_CACHE_LINE_SIZE 64\n"),
        );
        let raw = digest(&lane, &pair.krate, None, &pair.second);
        assert_eq!(raw, summed(&pair.second, None), "{row}");
        assert_ne!(raw, pair.digest, "{row}: the header names no prefix");
        let replaced = digest(&lane, &pair.krate, Some([named, &first]), &pair.second);
        assert_eq!(
            replaced, pair.digest,
            "{row}: the header names another prefix"
        );
        let (taken, other) = match gives {
            Some(record) => (summed(&pair.second, Some([named, record])), raw),
            None => (raw, pair.digest.clone()),
        };
        assert_ne!(taken, other, "{row}: the two records hold one digest");
        if gives == Some(first.as_str()) {
            assert_eq!(taken, pair.digest, "{row}");
        }
        written(&pair.record, relocatable_head(&machine, root, &taken));
        let step = recorded(&lane, &pair.krate, &pair.second, prefix);
        assert_eq!(step.code, Some(0), "{row}: {}", step.stderr);
        written(&pair.record, relocatable_head(&machine, root, &other));
        let step = recorded(&lane, &pair.krate, &pair.second, prefix);
        let reason = format!(
            "records headers with digest {other}, and this install's headers digest {taken};"
        );
        assert_eq!(step.code, Some(1), "{row}: {}", step.stderr);
        assert!(step.stderr.contains(&reason), "{row}: {}", step.stderr);
    }
    let step = recorded(&lane, &pair.krate, &pair.second, Some(""));
    let reason =
        "pkg-config --variable=prefix libdpdk answered 0 words where the query has one value";
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(step.stderr.contains(reason), "{}", step.stderr);
}

/// `install.sh` reads a target line by its bytes under a shell option it inherits. `BASHOPTS` in
/// the environment turns `nocasematch` on in each `bash` that starts with it, as the first run
/// shows, and under that option a `[[ ]]` match reads `/INCLUDE` as `/include` and `-include` as
/// a word that starts with `-I`. The record's root is the first install's prefix and `/INCLUDE`,
/// which gives no prefix, so the second install is compared by its raw digest, computed here from
/// its files: `record` accepts the record that holds that value and refuses the one that holds
/// the first's digest, naming the raw one as the install's. A reading of the root that was blind
/// to case would take the digest with the second's prefix replaced by that whole root, which is
/// neither value. Under the same option `normalize` replaces the include root of a line whose
/// `-include` stands ahead of it and keeps that word, where a match blind to case would replace
/// the `-include`.
#[test]
fn a_record_root_that_ends_in_another_case_of_include_gives_no_prefix_under_nocasematch() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let mut blind = lane.command("bash");
    blind
        .env("BASHOPTS", "nocasematch")
        .args(["-c", "[[ /INCLUDE == /include ]]"]);
    let blind = lane.run(blind);
    assert_eq!(blind.code, Some(0), "bash took no option: {}", blind.stderr);
    let raw = summed(&pair.second, None);
    assert_ne!(raw, pair.digest, "the header names no prefix");
    let machine = machine();
    let root = format!("{}/INCLUDE", shown(&pair.first));
    let under_the_option = |digest: &str| {
        written(&pair.record, relocatable_head(&machine, &root, digest));
        let mut command = record_command(&lane, &pair.krate, &pair.second);
        command.env("BASHOPTS", "nocasematch");
        lane.run(command)
    };
    let step = under_the_option(&raw);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let step = under_the_option(&pair.digest);
    let reason = format!(
        "records headers with digest {}, and this install's headers digest {raw};",
        pair.digest
    );
    refused(&step, &reason);
    let ahead = |root: &str| {
        format!("Target: {machine}-unknown-linux-gnu. Flags: -include rte_config.h {root} -Inative")
    };
    let mut normalize = lane.command("bash");
    normalize
        .env("BASHOPTS", "nocasematch")
        .arg(pair.krate.join("native/install.sh"))
        .arg("normalize")
        .arg(ahead(&format!("-I{root}")));
    let step = lane.run(normalize);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(step.stdout, format!("{}\n", ahead("-I<includedir>")));
}

/// `install.sh record` takes the install's flags as the words the tool's word `answer` prints,
/// and the word holds an answer to the table of its reader, as the
/// build does. The stand-in `pkg-config` prints, behind the pair's flags, a define whose value
/// holds a no-break space, or a further define on a second line. `record` stops at the word's
/// line for each: it names the flags query and the byte outside a word, the first of the
/// no-break space's two or the line feed ahead of the second line, and the record stays as it
/// stood.
#[test]
fn record_refuses_flags_that_hold_a_no_break_space_or_a_second_line_by_their_query() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    written(&pair.record, &pair.head);
    for (flag, byte) in [("-DNOTE=a\u{a0}b", "0xc2"), ("-DNOTE=1\n-DLATER=1", "0x0a")] {
        stated(&lane, "flag", Some(flag));
        let command = record_command(&lane, &pair.krate, &pair.second);
        let reason = format!(
            "pkg-config --cflags libdpdk spdk_nvme spdk_env_dpdk answered the byte {byte} at offset "
        );
        refused(&lane.run(command), &reason);
        assert_eq!(
            read(&pair.record),
            pair.head,
            "{flag:?}: the refusal changed the record"
        );
    }
}

/// `install.sh record` reads a record's include root from the first `-I` token of its line other
/// than `-Inative`, also where a later token would give another answer. The stand-in `pkg-config`
/// prints a second include root, `/b/include`, behind the pair's flags, and each record's line
/// holds it in the same place. In the first row the record's first root is the first install's
/// include root: `record` takes the first's prefix as the record's, accepts the record that
/// holds the first's digest and refuses the one that holds the second's raw digest. In the second
/// row the record's first root ends in another name than `include` and the later one ends in
/// `/include`: the line gives no prefix, and `record` accepts the record that holds the raw
/// digest and refuses the other. A reading that took the later root would replace the second's
/// prefix by `/b` and accept neither record of either row.
#[test]
fn a_record_line_of_several_include_roots_gives_its_first_to_record() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let machine = machine();
    let raw = summed(&pair.second, None);
    assert_ne!(raw, pair.digest, "the header names no prefix");
    let first = format!("{}/include", shown(&pair.first));
    let rows = [
        (first.as_str(), &pair.digest, &raw),
        ("/elsewhere/xinclude", &raw, &pair.digest),
    ];
    stated(&lane, "flag", Some("-I/b/include"));
    for (root, taken, other) in rows {
        let against = |digest: &str| {
            let head = format!(
                "Target: {machine}-unknown-linux-gnu. Flags: -I{root} {RELOCATABLE_FLAGS} -I/b/include -Inative\n\
                 Header digest: {digest}\nOutput: 0123456789abcdef\n"
            );
            written(&pair.record, head);
            lane.run(record_command(&lane, &pair.krate, &pair.second))
        };
        let step = against(taken);
        assert_eq!(step.code, Some(0), "{root}: {}", step.stderr);
        let step = against(other);
        let reason = format!(
            "records headers with digest {other}, and this install's headers digest {taken};"
        );
        refused(&step, &reason);
    }
}

/// `install.sh record` takes the install's prefix from its DPDK metadata, the value the header's
/// line is formed from, and not from the path `record` is called with. The second install is
/// reached through a link of the lane, and its metadata names the prefix and the include root it
/// was built at, as a `.pc` file names them whatever path it is read through. `record` over the
/// link takes the digest with that prefix replaced by the first's: it accepts the record that
/// holds the first's digest and writes the install's lineage, and refuses the one that holds the
/// second's raw digest, naming the first's as the install's. A `record` that replaced the path it
/// was called with would find no lead of that path in a header and take the raw digest.
#[test]
fn record_takes_an_install_s_prefix_from_its_metadata_and_not_from_the_path_it_is_called_with() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let raw = summed(&pair.second, None);
    assert_ne!(raw, pair.digest, "the header names no prefix");
    let link = lane.path("linked");
    linked(&pair.second, &link);
    let machine = machine();
    let first = format!("{}/include", shown(&pair.first));
    let second = shown(&pair.second);
    let against = |digest: &str| {
        written(&pair.record, relocatable_head(&machine, &first, digest));
        lane.run(record_command(&lane, &pair.krate, &link))
    };
    stated(&lane, "prefix", Some(&second));
    stated(&lane, "root", Some(&format!("{second}/include")));
    let step = against(&pair.digest);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let build = read(&pair.second.join("share/spdk-sys/build.txt"));
    let lineage = format!("{}{}", source(), inputs_of(&build));
    assert_eq!(read(&pair.record), format!("{}{lineage}", pair.head));
    let step = against(&raw);
    let reason = format!(
        "records headers with digest {raw}, and this install's headers digest {};",
        pair.digest
    );
    refused(&step, &reason);
}

/// A record taken at the root names the include root `/include`, whose prefix is the empty one.
/// `record` takes the second install's digest with its prefix replaced by that empty prefix,
/// computed here from the install's files: it accepts the record that holds that value and
/// refuses the one that holds the raw digest, naming the first as the install's. A `record` that
/// read the empty prefix as no prefix would accept the raw digest's record instead.
#[test]
fn a_record_root_of_include_alone_gives_record_the_empty_prefix() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let machine = machine();
    let second = shown(&pair.second);
    let raw = summed(&pair.second, None);
    let rootless = summed(&pair.second, Some([&second, ""]));
    assert_ne!(rootless, raw, "the header names no prefix");
    written(
        &pair.record,
        relocatable_head(&machine, "/include", &rootless),
    );
    let step = recorded(&lane, &pair.krate, &pair.second, None);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    written(&pair.record, relocatable_head(&machine, "/include", &raw));
    let step = recorded(&lane, &pair.krate, &pair.second, None);
    let reason =
        format!("records headers with digest {raw}, and this install's headers digest {rootless};");
    refused(&step, &reason);
}

/// The stand-in launcher of the case below. For the word `digest-prefixes` it writes its words,
/// each behind a NUL byte, to the file `STUB_WORDS` names, prints the line `STUB_ANSWER` holds
/// where that variable is set, and exits with `STUB_EXIT`, or 0 where that one is unset. Every
/// other word, which `record` starts for its header digest and its scratch directories, goes to
/// the checkout's launcher through the link `checkout-tool.sh` beside the stand-in.
const LAUNCHER: &str = concat!(
    "#!/usr/bin/env bash\n",
    "[ \"$2\" = digest-prefixes ] || exec bash \"$(dirname \"$0\")/checkout-tool.sh\" \"$@\"\n",
    "printf '%s\\0' \"$@\" > \"$STUB_WORDS\"\n",
    "[ -z \"${STUB_ANSWER+set}\" ] || printf '%s\\n' \"$STUB_ANSWER\"\n",
    "exit \"${STUB_EXIT:-0}\"\n",
);

/// `install.sh record` holds no copy of the prefix rule: it starts the word `digest-prefixes` of
/// the tool `native-install` through the launcher, with the install's include root, the prefix
/// its DPDK metadata names and the record's target line, and takes the digest as the word
/// answers. A stand-in launcher answers against the rule for the pair, whose roots give
/// prefixes. On `raw`, `record` accepts the record that holds the second install's raw digest and
/// refuses the one that holds the first's. On `record /elsewhere` and on `record ` with nothing
/// behind its space, it accepts the record that holds the digest with the second's prefix
/// replaced by `/elsewhere` and by the empty prefix. Each expected digest is computed here from
/// the install's files. Where the launcher exits 3, `record` exits 3 and leaves the record's
/// bytes, with an answer on its standard output and without one.
#[test]
fn record_takes_the_digest_s_prefixes_from_the_tool_and_stops_where_the_launcher_fails() {
    let lane = Lane::new();
    let pair = relocated(&lane, digest_crate(&lane));
    let launcher = lane.path("scripts/tool.sh");
    let checkout = lane.path("scripts/checkout-tool.sh");
    fs::rename(&launcher, &checkout)
        .unwrap_or_else(|error| panic!("{}: {error}", launcher.display()));
    executable(&launcher, LAUNCHER);
    let machine = machine();
    let (first, second) = (shown(&pair.first), shown(&pair.second));
    let root = format!("{first}/include");
    let raw = summed(&pair.second, None);
    let moved = summed(&pair.second, Some([&second, "/elsewhere"]));
    let rootless = summed(&pair.second, Some([&second, ""]));
    let digests = BTreeSet::from([&raw, &moved, &rootless, &pair.digest]);
    assert_eq!(digests.len(), 4, "the header names no prefix");
    let words = lane.path("words");
    let answered = |answer: Option<&str>, exit: Option<&str>, digest: &str| {
        written(&pair.record, relocatable_head(&machine, &root, digest));
        let mut command = record_command(&lane, &pair.krate, &pair.second);
        command.env("STUB_WORDS", &words);
        if let Some(answer) = answer {
            command.env("STUB_ANSWER", answer);
        }
        if let Some(exit) = exit {
            command.env("STUB_EXIT", exit);
        }
        lane.run(command)
    };
    let step = answered(Some("raw"), None, &raw);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let line = relocatable_head(&machine, &root, &raw);
    let line = line
        .lines()
        .next()
        .expect("the head opens with the target line");
    let started = format!("native-install\0digest-prefixes\0{second}/include\0{second}\0{line}\0");
    assert_eq!(read(&words), started);
    let step = answered(Some("raw"), None, &pair.digest);
    let reason = format!(
        "records headers with digest {}, and this install's headers digest {raw};",
        pair.digest
    );
    refused(&step, &reason);
    for (answer, digest) in [("record /elsewhere", &moved), ("record ", &rootless)] {
        let step = answered(Some(answer), None, digest);
        assert_eq!(step.code, Some(0), "{answer:?}: {}", step.stderr);
    }
    for answer in [None, Some("raw")] {
        let step = answered(answer, Some("3"), &raw);
        assert_eq!(step.code, Some(3), "{answer:?}: {}", step.stderr);
        assert_eq!(
            read(&pair.record),
            relocatable_head(&machine, &root, &raw),
            "{answer:?}"
        );
    }
}

/// The digest script takes `--prefixes` only with both prefixes ahead of an include root and
/// only where neither prefix holds a line feed, which would end the pattern it searches by and
/// the line `sed` replaces in. Every other form exits 2 and prints no digest.
#[test]
fn the_digest_script_refuses_a_prefix_with_a_line_feed_and_a_missing_word() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let config = build_config(&shown(&install), "");
    relocatable_install(&lane, &krate, &install, &config);
    let mut short = lane.command("bash");
    short
        .arg(krate.join("native/header-digest.sh"))
        .args(["--prefixes", "/a", "/b"]);
    let steps = [
        digested(&lane, &krate, Some(["/a\n/b", "/c"]), &install),
        digested(&lane, &krate, Some(["/a", "/c\n"]), &install),
        lane.run(short),
    ];
    for step in steps {
        assert_eq!(step.code, Some(2), "{}", step.stderr);
        assert_eq!(step.stdout, "", "{}", step.stderr);
        let usage = "--prefixes takes an install prefix and a record prefix without a line feed";
        assert!(step.stderr.contains(usage), "{}", step.stderr);
    }
}

/// The line GCC's driver writes of itself on standard error, by which the digest script tells its
/// driver (row D1 of the script's table).
const GCC_BANNER: &str = "gcc version 11.5.0 (stand-in)";

/// The words behind each refusal of a listing: the row `name` of the table in the digest script.
fn row(name: &str) -> String {
    format!(" (row {name} of the table of the listing in {DIGEST})\n")
}

/// `plain_install` makes `include` under `install` as the include root of a stand-in install that
/// the host's `cc` reads: the three headers of [`HEADERS`], with an `rte_config.h` that includes
/// `rte_build_config.h` as the installed one does. It returns the root.
fn plain_install(install: &Path) -> PathBuf {
    let root = install.join("include");
    made(&root.join("spdk"));
    written(
        &root.join("rte_config.h"),
        "#include <rte_build_config.h>\n",
    );
    written(
        &root.join("rte_build_config.h"),
        "#define RTE_MACHINE stub\n",
    );
    written(
        &root.join("spdk/version.h"),
        "#define SPDK_VERSION_MAJOR 25\n",
    );
    root
}

/// `stand_in_driver` writes `cc` into the lane's `bin/`, ahead of the host's compiler. Each start
/// appends one line to the lane's `starts`. Asked to preprocess the three names of row L1 of the
/// script's table it answers as GCC does, and started
/// with `-v` it writes `banner` on standard error; both exit 0. Every other start writes its
/// working directory and then its words, one a line, into the lane's `started`, and prints the
/// bytes of the lane's `listing`. `banner` holds no single quote.
fn stand_in_driver(lane: &Lane, banner: &str) {
    let script = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "echo start >> {starts}\n",
            "case \" $* \" in\n",
            "  *' -E '*) echo '11 __clang__ __clang_version__'; exit 0 ;;\n",
            "  *' -v '*) printf '%s\\n' '{banner}' >&2; exit 0 ;;\n",
            "esac\n",
            "{{ pwd -P; printf '%s\\n' \"$@\"; }} > {started}\n",
            "exec cat {listing}\n",
        ),
        starts = shown(&lane.path("starts")),
        banner = banner,
        started = shown(&lane.path("started")),
        listing = shown(&lane.path("listing")),
    );
    executable(&lane.bin().join("cc"), &script);
}

/// `stream_of` is the digest the script's header states for the headers `names` under `root`: the
/// SHA-256 of each name, a NUL byte and the header's bytes, in the order given.
fn stream_of(root: &Path, names: &[&str]) -> String {
    let mut stream = Vec::new();
    for name in names {
        stream.extend_from_slice(name.as_bytes());
        stream.push(0);
        stream.extend_from_slice(&bytes(&root.join(name)));
    }
    hexdigest(&stream)
}

/// The digest's compiler starts as the build script starts the shim's: in the crate's directory,
/// with `-Inative` ahead of the install's flags and the source as `native/bindings.h`. The
/// stand-in driver writes down the directory it was started in and its words, and the script is
/// started from another directory by its full path. A script that started its compiler in
/// `native/`, with the source `bindings.h` and `-I.` behind the flags, resolves a forced include
/// and a relative search directory from another directory than the shim's compile does. The
/// stand-in lists the install's forced `rte_config.h` and one header more, and the run prints
/// the digest of those two.
#[test]
fn the_digest_starts_its_compiler_in_the_crate_s_directory_in_the_shim_s_form() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    stand_in_driver(&lane, GCC_BANNER);
    written(
        &lane.path("listing"),
        format!(
            "x: native/bindings.h {0}/rte_config.h {0}/spdk/version.h\n",
            shown(&root)
        ),
    );
    let step = digested(&lane, &krate, None, &install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let physical =
        fs::canonicalize(&krate).unwrap_or_else(|error| panic!("{}: {error}", krate.display()));
    let mut expected = vec![
        physical.display().to_string(),
        "-Inative".to_owned(),
        format!("-I{}", root.display()),
    ];
    expected.extend(RELOCATABLE_FLAGS.split(' ').map(str::to_owned));
    expected.extend(["-M", "-MT", "x", "native/bindings.h"].map(str::to_owned));
    let started = read(&lane.path("started"));
    let started: Vec<&str> = started.lines().collect();
    assert_eq!(
        started, expected,
        "the directory and the words the digest's compiler started with"
    );
    let listed = stream_of(&root, &["rte_config.h", "spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
}

/// The digest script refuses a forced include that its compiler reads outside the include root.
/// GCC looks the file of `-include` up in its working directory ahead of its search directories,
/// and the shim's `-Inative` stands ahead of the install's root. A second `rte_config.h` in the
/// crate's directory, and then one under `native/`, is the file both compiles read in the
/// install's place: a script that passed it over would print the digest of the install's headers
/// for a shim compiled against another header. The script exits 1, prints no digest and names
/// the flag's file, the name the listing gives it and row L6. A forced file of a search
/// directory that the words spell through a `..` from the include root, `<root>/../vendor`, is
/// listed under a name that opens with the root and stands beside it: a script that held a
/// forced file to the root by the lead of its name alone would print a digest, with that file
/// hashed as a header of the install. The script refuses it by the same words. The listing does
/// not say which of its names a word forced in, so the row judges each listed name that is the
/// forced word or ends in a slash and it: with the install's `rte_config.h` forced in and
/// included once more as `spdk/../rte_config.h`, one listing holds both names, the second
/// through a `..` that stays inside the root, and the script refuses the second by the same
/// words. A name that matches no forced word is not judged for a `..`: the vendor's header,
/// included and not forced, is hashed at the
/// path the listing gives, and the digest is the one computed here. A word that spells a
/// forced file in another form than `-include <file>` is in none of the forms of row C2 and is
/// refused by that word. Without the second
/// file the digest is the one computed here from the install's three headers, before and after.
#[test]
fn a_forced_include_that_stands_outside_the_include_root_is_refused_by_its_file_and_its_name() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    let plain = summed(&install, None);
    assert_eq!(digest(&lane, &krate, None, &install), plain);
    for beside in ["rte_config.h", "native/rte_config.h"] {
        let second = krate.join(beside);
        written(&second, "#define RTE_MACHINE second\n");
        let step = digested(&lane, &krate, None, &install);
        let reason = format!(
            "header-digest.sh: cc lists the forced include rte_config.h as {beside}, outside the include root{}",
            row("L6")
        );
        refused(&step, &reason);
        assert_eq!(step.stdout, "", "{beside}: {}", step.stderr);
        fs::remove_file(&second).unwrap_or_else(|error| panic!("{}: {error}", second.display()));
    }
    let vendor = install.join("vendor");
    made(&vendor);
    written(&vendor.join("config.h"), "#define VENDOR 1\n");
    let through = format!("{}/../vendor", shown(&root));
    let with = |words: &[&str]| {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(&root)
            .arg(format!("-I{through}"))
            .arg(format!("-I{}", root.display()))
            .args(words);
        lane.run(command)
    };
    let step = with(&["-include", "config.h", "-march=native"]);
    refused(
        &step,
        &format!(
            "header-digest.sh: cc lists the forced include config.h as {through}/config.h, outside the include root{}",
            row("L6")
        ),
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    written(
        &krate.join("native/bindings.h"),
        format!("#include <config.h>\n{BINDINGS}"),
    );
    let step = with(&["-march=native"]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["../vendor/config.h", "spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
    written(
        &krate.join("native/bindings.h"),
        format!("#include <spdk/../rte_config.h>\n{BINDINGS}"),
    );
    let step = digested(&lane, &krate, None, &install);
    refused(
        &step,
        &format!(
            "header-digest.sh: cc lists the forced include rte_config.h as {}/spdk/../rte_config.h, outside the include root{}",
            shown(&root),
            row("L6")
        ),
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    written(&krate.join("native/bindings.h"), BINDINGS);
    for word in [
        "-includerte_config.h",
        "--include=rte_config.h",
        "-imacrosrte_config.h",
    ] {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(&root)
            .arg(format!("-I{}", root.display()))
            .args([word, "-march=native"]);
        let step = lane.run(command);
        refused(&step, &outside_the_table(word));
        assert_eq!(step.stdout, "", "{word}: {}", step.stderr);
    }
    assert_eq!(digest(&lane, &krate, None, &install), plain);
}

/// `outside_the_table` is the digest script's refusal of `word`, a word of its caller's in none
/// of the forms of row C2 of the script's table, up to its list of the forms.
fn outside_the_table(word: &str) -> String {
    format!(
        "header-digest.sh: the word {word} is in none of the three forms the digest takes of its caller's words (row C2): "
    )
}

/// `without_a_file` is the digest script's refusal of a word `-include` that stands ahead of
/// `behind`, which is no file's name: no word, an empty one or one that opens with `-` or `@`.
fn without_a_file(behind: &str) -> String {
    format!(
        "header-digest.sh: the word -include takes its file from the word behind it, which is not empty and opens with neither `-` nor `@`, and stands ahead of {behind} (row C2)\n"
    )
}

/// The digest script takes three forms of a word behind the include root and refuses every other
/// word by the word and row C2, ahead of its first start of `cc`: `-I` and a path that opens
/// with `/`, `-include` and its file, and a word that opens with `-m` and goes on. A script that
/// refused a list of the spellings that force a file in refuses seven of these rows as well,
/// behind a start of `cc`: `-Wp,`, `-Xpreprocessor`, a response file, and an `-include` that no
/// file follows or whose file is empty or opens with `-` or with `@`. It hands each word of
/// the other twelve rows to its compiler. Two targets of `-MT`, the first spelled `x:`, make
/// GCC write a file that nothing includes as the first name behind `x: `. `-MQ`, `-MP`, `-MF`
/// and `-MD` name a target or a file for the listing. The others are a second source, a
/// define, the word `-m` alone, and a search directory in another spelling: by a relative
/// path, by `--include-directory=` and apart from its path. The stand-in driver answers as GCC
/// and lists the install's forced file and one header more, so such a script prints a digest
/// for each of the twelve. Here each run exits 1, prints no digest, names the word
/// and the row and starts the driver not once. An `-include` that no file follows is refused
/// the same way, where it would take the next word, the script's own `-M` among them, for its
/// file, and so is one whose file opens with `@`, which GCC reads as a response file there
/// too. With each of the three forms twice the host's `cc` gives the digest computed here from
/// the install's headers, the second forced file among them. That file includes a header
/// that the second search directory alone holds, so a script that dropped the second `-I` word
/// ends with its compiler's failure.
#[test]
fn a_word_outside_the_three_forms_of_the_caller_s_words_is_refused_ahead_of_the_first_start_of_cc()
{
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    let spelled = shown(&root);
    written(&root.join("unread.h"), "#define UNREAD 1\n");
    written(&krate.join("extra.h"), "#define EXTRA 1\n");
    written(&krate.join("resp"), "-include extra.h\n");
    written(
        &lane.path("listing"),
        format!("x: native/bindings.h {spelled}/rte_config.h {spelled}/spdk/version.h\n"),
    );
    stand_in_driver(&lane, GCC_BANNER);
    let with = |words: &[&str]| {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(&root)
            .arg(format!("-I{spelled}"))
            .args(["-include", "rte_config.h"])
            .args(words);
        lane.run(command)
    };
    let unread = format!("{spelled}/unread.h");
    let directory = format!("--include-directory={spelled}");
    let listed = shown(&lane.path("listed"));
    let rows: Vec<(Vec<&str>, String)> = vec![
        (vec!["-MT", "x:", "-MT", &unread], outside_the_table("-MT")),
        (vec!["-MTx:", "-MT", &unread], outside_the_table("-MTx:")),
        (
            vec!["-Wp,-include,extra.h"],
            outside_the_table("-Wp,-include,extra.h"),
        ),
        (vec!["@resp"], outside_the_table("@resp")),
        (
            vec!["-Xpreprocessor", "-include", "-Xpreprocessor", "extra.h"],
            outside_the_table("-Xpreprocessor"),
        ),
        (vec![&directory], outside_the_table(&directory)),
        (vec!["-march=native", "-include"], without_a_file("no word")),
        (
            vec!["-include", "", "-march=native"],
            without_a_file("the word ``"),
        ),
        (
            vec!["-include", "-march=native"],
            without_a_file("the word `-march=native`"),
        ),
        (
            vec!["-include", "@resp"],
            without_a_file("the word `@resp`"),
        ),
        (vec!["-MQ", "y"], outside_the_table("-MQ")),
        (vec!["-MP"], outside_the_table("-MP")),
        (vec!["-MF", &listed], outside_the_table("-MF")),
        (vec!["-MD"], outside_the_table("-MD")),
        (vec![&unread], outside_the_table(&unread)),
        (
            vec!["-DRTE_MACHINE=other"],
            outside_the_table("-DRTE_MACHINE=other"),
        ),
        (vec!["-Iinclude"], outside_the_table("-Iinclude")),
        (vec!["-I", &spelled], outside_the_table("-I")),
        (vec!["-m"], outside_the_table("-m")),
    ];
    let starts = lane.path("starts");
    let mut passed_over = Vec::new();
    for (words, reason) in &rows {
        let step = with(words);
        let started = starts.exists();
        if started {
            fs::remove_file(&starts)
                .unwrap_or_else(|error| panic!("{}: {error}", starts.display()));
        }
        let refused =
            step.code == Some(1) && step.stdout.is_empty() && step.stderr.contains(reason);
        if !refused || started {
            passed_over.push(format!(
                "{words:?}: exit {:?}, printed {:?}, started cc: {started}, wrote {:?}",
                step.code, step.stdout, step.stderr
            ));
        }
    }
    assert!(
        passed_over.is_empty(),
        "the script did not refuse each row by its word and row C2 ahead of a start of cc:\n{}",
        passed_over.join("\n")
    );
    let driver = lane.bin().join("cc");
    fs::remove_file(&driver).unwrap_or_else(|error| panic!("{}: {error}", driver.display()));
    let beside = krate.join("extra.h");
    fs::remove_file(&beside).unwrap_or_else(|error| panic!("{}: {error}", beside.display()));
    written(
        &root.join("extra.h"),
        "#include <beside.h>\n#define EXTRA 2\n",
    );
    let second = lane.path("second");
    made(&second);
    written(&second.join("beside.h"), "#define BESIDE 1\n");
    let searched = format!("-I{}", shown(&second));
    let step = with(&[
        &searched,
        "-include",
        "extra.h",
        "-march=native",
        "-mtune=native",
    ]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let names = [
        "extra.h",
        "rte_build_config.h",
        "rte_config.h",
        "spdk/version.h",
    ];
    assert_eq!(step.stdout, format!("{}\n", stream_of(&root, &names)));
}

/// The digest's compile puts `-Inative` ahead of the install's flags, as the shim's does, and
/// `regenerate.sh` puts it behind them for the compiler that makes the bindings. Where `native/`
/// and the include root hold a header under one name, the two orders read two files. Row L7 of
/// the script's table takes two files of `native/` in a listing, `bindings.h` and `shim.h`, so
/// the script refuses an include root that holds an entry of either name.
/// `native/bindings.h` includes `shim.h`, which stands in `native/`:
/// the digest is the one computed here from the install's three headers. With a second
/// `shim.h` in the include root, a script that read the listing alone would print that
/// same digest, which leaves out the header the other order reads. The script exits 1, prints
/// no digest and names the file, the root and row L7. The refusal reads the directory and not
/// the listing: with the header in the include root alone the script refuses the root as well.
#[test]
fn a_header_of_native_that_the_include_root_holds_as_well_is_refused_by_its_name() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    written(
        &krate.join("native/bindings.h"),
        "#include <shim.h>\n#include <spdk/version.h>\n",
    );
    let own = krate.join("native/shim.h");
    written(&own, "#define SHIM_OWN 1\n");
    assert_eq!(
        digest(&lane, &krate, None, &install),
        summed(&install, None)
    );
    written(&root.join("shim.h"), "#define SHIM_INSTALLED 1\n");
    let reason = format!(
        "header-digest.sh: the include root {} holds shim.h, the name of a header of the crate, which an install header would read from native/ in this listing and from the include root in the regeneration{}",
        shown(&root),
        row("L7")
    );
    let step = digested(&lane, &krate, None, &install);
    refused(&step, &reason);
    assert_eq!(step.stdout, "", "{}", step.stderr);
    fs::remove_file(&own).unwrap_or_else(|error| panic!("{}: {error}", own.display()));
    let step = digested(&lane, &krate, None, &install);
    refused(&step, &reason);
    assert_eq!(step.stdout, "", "{}", step.stderr);
}

/// Row L7 holds for every directory that an `-I` of the caller's words names, and not for the
/// include root alone. `regenerate.sh` puts each of those directories ahead of `-Inative`, so
/// for a name that `native/` and one of them hold, its compile reads the directory's file where
/// the digest's reads the file of `native/`: a script that looked in the include root alone
/// would print the digest of the install's three headers, which leaves that file out.
/// `native/bindings.h` includes `shim.h`, which stands in `native/`, and the words name the
/// include root, a second directory below it and a third beside the install. With a `shim.h` in
/// the second
/// directory alone, and then in the third alone, the script exits 1, prints no digest and names
/// the header, the directory that holds the other and row L7. With `shim.h` in no
/// directory of the words, before and after, the digest is the one computed here from the
/// install's three headers.
#[test]
fn a_header_of_native_that_a_further_search_directory_holds_as_well_is_refused_by_that_directory() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    written(
        &krate.join("native/bindings.h"),
        "#include <shim.h>\n#include <spdk/version.h>\n",
    );
    written(&krate.join("native/shim.h"), "#define SHIM_OWN 1\n");
    let second = root.join("vendor");
    let third = lane.path("third");
    made(&second);
    made(&third);
    let run = || {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(&root)
            .args([&root, &second, &third].map(|directory| format!("-I{}", shown(directory))))
            .args(RELOCATABLE_FLAGS.split(' '));
        lane.run(command)
    };
    let plain = format!("{}\n", summed(&install, None));
    let none = run();
    assert_eq!(none.code, Some(0), "{}", none.stderr);
    assert_eq!(none.stdout, plain);
    let mut passed_over = Vec::new();
    for directory in [&second, &third] {
        let other = directory.join("shim.h");
        written(&other, "#define SHIM_INSTALLED 1\n");
        let step = run();
        let reason = format!(
            "header-digest.sh: the search directory {} holds shim.h, the name of a header of the crate, which an install header would read from native/ in this listing and from that directory in the regeneration{}",
            shown(directory),
            row("L7")
        );
        if step.code != Some(1) || !step.stdout.is_empty() || !step.stderr.contains(&reason) {
            passed_over.push(format!(
                "{}: exit {:?}, printed {:?}, wrote {:?}",
                other.display(),
                step.code,
                step.stdout,
                step.stderr
            ));
        }
        fs::remove_file(&other).unwrap_or_else(|error| panic!("{}: {error}", other.display()));
    }
    assert!(
        passed_over.is_empty(),
        "the script did not refuse each install by the header, the directory that holds the other and row L7:\n{}",
        passed_over.join("\n")
    );
    let none = run();
    assert_eq!(none.code, Some(0), "{}", none.stderr);
    assert_eq!(none.stdout, plain);
}

/// `dotted` is the digest script's refusal of the forced file `file`, which holds an empty
/// component or a component `.` or `..`, up to its reason.
fn dotted(file: &str) -> String {
    format!(
        "header-digest.sh: the forced file {file} of the word -include holds an empty component or a component `.` or `..` (row C2): "
    )
}

/// Row C2 takes no forced file with an empty component or a component `.` or `..`. GCC lists a
/// forced file that it
/// finds in a search directory under the word's spelling, so the stream would hold one header
/// under a second name, and one that it finds in its working directory without a leading `./`,
/// another name than the word spells. A file stands at the place that each row's word names
/// from the crate's directory, the last row's without the slash that ends it: the component
/// behind that slash is empty, and GCC opens no file by such a word. Each run exits 1, prints no
/// digest, names the word and row C2 and starts the driver not once, where a script that handed
/// the word on starts the stand-in driver. `spdk/version.h` as a forced
/// file holds no such component: with the host's `cc` the digest is the one computed here from
/// that header. So is the digest for the same header by its absolute path: the slash that
/// opens the path parts no component, and a script that read an empty component ahead of it
/// would refuse the word.
#[test]
fn a_forced_file_with_a_component_of_one_dot_or_two_is_refused_ahead_of_the_first_start_of_cc() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    let spelled = shown(&root);
    made(&krate.join("spdk"));
    written(&krate.join("rte_config.h"), "#define RTE_MACHINE beside\n");
    written(
        &krate.join("spdk/rte_config.h"),
        "#define RTE_MACHINE below\n",
    );
    written(
        &lane.path("crates/rte_config.h"),
        "#define RTE_MACHINE above\n",
    );
    written(
        &lane.path("listing"),
        format!("x: native/bindings.h {spelled}/spdk/version.h\n"),
    );
    stand_in_driver(&lane, GCC_BANNER);
    let with = |file: &str| {
        let mut command = lane.command("bash");
        command
            .arg(krate.join("native/header-digest.sh"))
            .arg(&root)
            .arg(format!("-I{spelled}"))
            .args(["-include", file, "-march=native"]);
        lane.run(command)
    };
    let starts = lane.path("starts");
    let mut passed_over = Vec::new();
    for file in [
        "./rte_config.h",
        ".//rte_config.h",
        "../rte_config.h",
        "spdk/../rte_config.h",
        "spdk//rte_config.h",
        "rte_config.h/",
    ] {
        let place = krate.join(file.trim_end_matches('/'));
        assert!(place.is_file(), "no file stands at {}", place.display());
        let step = with(file);
        let started = starts.exists();
        if started {
            fs::remove_file(&starts)
                .unwrap_or_else(|error| panic!("{}: {error}", starts.display()));
        }
        let refused =
            step.code == Some(1) && step.stdout.is_empty() && step.stderr.contains(&dotted(file));
        if !refused || started {
            passed_over.push(format!(
                "{file}: exit {:?}, printed {:?}, started cc: {started}, wrote {:?}",
                step.code, step.stdout, step.stderr
            ));
        }
    }
    assert!(
        passed_over.is_empty(),
        "the script did not refuse each forced file by the word and row C2 ahead of a start of cc:\n{}",
        passed_over.join("\n")
    );
    let driver = lane.bin().join("cc");
    fs::remove_file(&driver).unwrap_or_else(|error| panic!("{}: {error}", driver.display()));
    let step = with("spdk/version.h");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
    let step = with(&format!("{spelled}/spdk/version.h"));
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(step.stdout, format!("{listed}\n"));
}

/// The digest script refuses an include root that does not open with `/`. The compiler reads a
/// relative root from its working directory: the crate holds the headers under `include` and,
/// with another `spdk/version.h`, under `native/include`, and a script that started its compiler
/// in `native/` would print the digest of the second set for a root the shim's compile reads as
/// the first. The script exits 1, prints no digest and names the root. The same
/// directory by its full path has the digest computed here from its files.
#[test]
fn a_relative_include_root_is_refused_by_its_name() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    plain_install(&krate);
    let second = plain_install(&krate.join("native"));
    written(
        &second.join("spdk/version.h"),
        "#define SPDK_VERSION_MAJOR 26\n",
    );
    let mut command = lane.command("bash");
    command
        .arg("native/header-digest.sh")
        .args(["include", "-Iinclude"])
        .args(RELOCATABLE_FLAGS.split(' '))
        .current_dir(&krate);
    let step = lane.run(command);
    refused(
        &step,
        "header-digest.sh: the include root include opens with no slash; the compiler would resolve it from the crate directory\n",
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    assert_eq!(digest(&lane, &krate, None, &krate), summed(&krate, None));
}

/// `driven` starts the scratch crate's digest script over `install` with the flags of
/// [`digested`] and, where `option` is set, with `BASHOPTS` naming `nocasematch`, which turns
/// that option on in each `bash` that starts with it.
fn driven(lane: &Lane, krate: &Path, install: &Path, option: bool) -> Run {
    let root = install.join("include");
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/header-digest.sh"))
        .arg(&root)
        .arg(format!("-I{}", root.display()))
        .args(RELOCATABLE_FLAGS.split(' '));
    if option {
        command.env("BASHOPTS", "nocasematch");
    }
    lane.run(command)
}

/// The digest script turns `nocasematch` off ahead of its first match, as the install script
/// does: no line of it outside a comment holds `[[` or opens a `case` ahead of the line
/// `shopt -u nocasematch`. A shell that inherits `BASHOPTS` can start with the option on, and a
/// match would then be blind to case. Under that option the script refuses a stand-in driver
/// that writes GCC's line of itself in capitals, as it does without the option, and names the
/// line; a script that matched under the inherited option would take that driver for GCC and
/// print a digest. The stand-in that writes GCC's own line gives one digest with the option and
/// without it.
#[test]
fn the_digest_script_turns_nocasematch_off_ahead_of_its_first_match() {
    let lines = code_lines(DIGEST);
    let off = lines
        .iter()
        .position(|line| line == "shopt -u nocasematch")
        .expect("the digest script turns `nocasematch` off");
    let matched = lines
        .iter()
        .position(|line| line.contains("[[ ") || line.trim_start().starts_with("case "))
        .expect("the digest script matches a pattern");
    assert!(
        off < matched,
        "the digest script matches a pattern ahead of `shopt -u nocasematch`: {}",
        lines[matched]
    );
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    written(
        &lane.path("listing"),
        format!(
            "x: native/bindings.h {0}/rte_config.h {0}/spdk/version.h\n",
            shown(&root)
        ),
    );
    stand_in_driver(&lane, GCC_BANNER);
    let plain = driven(&lane, &krate, &install, false);
    assert_eq!(plain.code, Some(0), "{}", plain.stderr);
    let listed = stream_of(&root, &["rte_config.h", "spdk/version.h"]);
    assert_eq!(plain.stdout, format!("{listed}\n"));
    let under_the_option = driven(&lane, &krate, &install, true);
    assert_eq!(
        under_the_option.code,
        Some(0),
        "{}",
        under_the_option.stderr
    );
    assert_eq!(under_the_option.stdout, plain.stdout);
    let capitals = GCC_BANNER.to_uppercase();
    stand_in_driver(&lane, &capitals);
    for option in [false, true] {
        let step = driven(&lane, &krate, &install, option);
        refused(
            &step,
            &format!(
                "cc is not GCC, whose dependency listing alone the digest reads (row D1); `cc -v` wrote: {capitals}\n"
            ),
        );
        assert_eq!(step.stdout, "", "nocasematch {option}: {}", step.stderr);
    }
}

/// The digest script reads a dependency listing in GCC's form alone, so it asks its driver what
/// it is and refuses another by the name that driver gives itself. The stand-in answers the
/// three names of row L1 as GCC does and `cc -v`
/// as Clang does, and lists `a/b.h` for the install's header `a\b.h`, as Clang writes a name's
/// backslash; a file `a/b.h` stands in the root. A script that read that listing would print the
/// digest of a file no compile read, since its refusal of an escaped name sees no backslash. The
/// script exits 1, prints no digest, names the driver's first line and starts the driver for no
/// listing. The same listing behind GCC's line is read and gives the digest of the files it
/// names, and a driver whose `-v` fails behind GCC's answer to the three names is refused as
/// well. So is a driver that writes a NUL byte inside the opening words of GCC's line: a
/// script that kept the line in a shell's variable as the driver wrote it would lose the byte,
/// read GCC's line and print that digest. The refusal names the line with a dollar sign in
/// the byte's place. Row D1 bounds what the script reads of the driver: a stand-in that
/// writes GCC's line and, behind it, a second line that brings what it writes to the bound's
/// bytes is read and gives that digest, and one that writes a byte more is refused by the
/// bound, where a script that kept all a driver wrote, or counted it without its last line
/// feed, would read GCC's line and print the digest.
#[test]
fn a_driver_that_is_not_gcc_is_refused_by_the_name_it_gives_itself() {
    const BANNER_BYTES_MAX: usize = 1 << 16;
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    made(&root.join("a"));
    written(&root.join("a\\b.h"), "#define HEADER 1\n");
    written(&root.join("a/b.h"), "#define BESIDE 1\n");
    written(
        &lane.path("listing"),
        format!(
            "x: native/bindings.h {0}/rte_config.h {0}/a/b.h\n",
            shown(&root)
        ),
    );
    let clang = "clang version 15.0.7 (AWS 15.0.7-3.amzn2023.0.4)";
    stand_in_driver(&lane, &format!("{clang}\nTarget: aarch64-amazon-linux-gnu"));
    let step = digested(&lane, &krate, None, &install);
    refused(
        &step,
        &format!(
            "header-digest.sh: cc is not GCC, whose dependency listing alone the digest reads (row D1); `cc -v` wrote: {clang}\n"
        ),
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    assert!(
        !lane.path("started").exists(),
        "the script started the driver it refused for a listing"
    );
    stand_in_driver(&lane, GCC_BANNER);
    let step = digested(&lane, &krate, None, &install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["a/b.h", "rte_config.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
    let failing = concat!(
        "#!/bin/sh\n",
        "case \" $* \" in *' -E '*) echo '11 __clang__ __clang_version__'; exit 0 ;; esac\n",
        "exit 1\n",
    );
    executable(&lane.bin().join("cc"), failing);
    let step = digested(&lane, &krate, None, &install);
    refused(
        &step,
        "header-digest.sh: `cc -v` failed, so the script cannot tell its driver (row D1)\n",
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    let parted = format!(
        concat!(
            "#!/bin/sh\n",
            "case \" $* \" in\n",
            "  *' -E '*) echo '11 __clang__ __clang_version__'; exit 0 ;;\n",
            "  *' -v '*) printf 'gcc ver\\000sion 11.5.0 (stand-in)\\n' >&2; exit 0 ;;\n",
            "esac\n",
            "exec cat {listing}\n",
        ),
        listing = shown(&lane.path("listing")),
    );
    executable(&lane.bin().join("cc"), &parted);
    let step = digested(&lane, &krate, None, &install);
    refused(
        &step,
        "header-digest.sh: cc is not GCC, whose dependency listing alone the digest reads (row D1); `cc -v` wrote: gcc ver$sion 11.5.0 (stand-in)\n",
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    // The stand-in writes its banner and one line feed behind it.
    let lead = format!("{GCC_BANNER}\nConfigured with: ");
    let fill = BANNER_BYTES_MAX - 1 - lead.len();
    stand_in_driver(&lane, &format!("{lead}{}", "c".repeat(fill)));
    let step = digested(&lane, &krate, None, &install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(step.stdout, format!("{listed}\n"));
    stand_in_driver(&lane, &format!("{lead}{}", "c".repeat(fill + 1)));
    let step = digested(&lane, &krate, None, &install);
    refused(
        &step,
        "header-digest.sh: `cc -v` wrote more than 65536 bytes, and the script reads no more of its driver (row D1)\n",
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
}

/// `listed_through` starts the scratch crate's digest script over the include root `root` with
/// `directory` as the one search directory of its flags.
fn listed_through(lane: &Lane, krate: &Path, root: &Path, directory: &Path) -> Run {
    let mut command = lane.command("bash");
    command
        .arg(krate.join("native/header-digest.sh"))
        .arg(root)
        .arg(format!("-I{}", directory.display()))
        .arg("-march=native");
    lane.run(command)
}

/// `behind` is the digest script's refusal of `line`, a line that stands behind the end of the
/// listing's one rule.
fn behind(line: &str) -> String {
    format!(
        "header-digest.sh: cc lists a line behind the end of its one rule: {line}{}",
        row("L4")
    )
}

/// The digest script reads the listing as the one rule it is, and each line of the rule but its
/// last ends in GCC's continuation. GCC writes a line feed that a name holds as it stands. The
/// install's `spdk/version.h` is found through a search directory whose name holds one, so the
/// header's name falls on two lines, and a file stands at each of the two cut names: `sub` in the
/// include root and `spdk/version.h` under it. A script that tested the listing's last line alone
/// for a missing continuation would print the digest of those two files in the header's place.
/// The script exits 1, prints no digest and names the row and the line behind the rule's end.
/// Through the root itself the header under it has the digest computed here.
#[test]
fn a_name_that_holds_a_line_feed_is_refused_and_no_file_at_a_cut_name_is_hashed() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let root = plain_install(&lane.path("first"));
    let spelled = shown(&root);
    let broken = PathBuf::from(format!("{spelled}/sub\n{spelled}"));
    made(&broken.join("spdk"));
    written(
        &broken.join("spdk/version.h"),
        "#define SPDK_VERSION_MAJOR 27\n",
    );
    written(&root.join("sub"), "#define CUT 1\n");
    let step = listed_through(&lane, &krate, &root, &broken);
    refused(&step, &behind(&format!("{spelled}/spdk/version.h")));
    assert_eq!(step.stdout, "", "{}", step.stderr);
    let step = listed_through(&lane, &krate, &root, &root);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
}

/// The digest script reads the prerequisites of the listing's one rule and no other word. Row
/// C2 takes no word of the caller's that names a target, and rows L3 and L4 hold the listing
/// itself to one rule, so the stand-in driver prints the four listings. The first is GCC's
/// under `-MP`: behind the rule a blank line and a phony target for each prerequisite, and a
/// file stands in the include root under each such target's name, a header's name and a colon.
/// The second is GCC's for two targets ahead of the script's own, and the first is a file of the
/// root that nothing includes. The third is GCC's where the first of two such targets is spelled
/// `x:`: the line opens as the script's own rule does, the file that nothing includes is the
/// first name behind `x: `, and the script's own target is left behind it as the word `x:`. The
/// fourth names, behind the rule's own names, one of the files whose name ends in a colon. A
/// script that read every word of every line, or took `x: ` at the line's start for the whole
/// test of its target, would hash those files. The script exits 1 and prints no digest: it
/// names the line behind the rule's end, the rule that does not open with its one target, and
/// the name that ends in a colon behind that target. The rule alone gives the digest computed
/// here from the headers it names, with the files in place.
#[test]
fn a_phony_target_and_a_second_target_are_refused_and_no_file_under_their_names_is_hashed() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    for name in HEADERS {
        written(&root.join(format!("{name}:")), "#define PHONY 1\n");
    }
    written(&root.join("unread.h"), "#define UNREAD 1\n");
    stand_in_driver(&lane, GCC_BANNER);
    let spelled = shown(&root);
    let unread = format!("{spelled}/unread.h");
    let names = format!("native/bindings.h {spelled}/rte_config.h {spelled}/spdk/version.h");
    let colon = |name: &str| {
        format!(
            "header-digest.sh: cc lists a name that ends in a colon behind its one target, as a second list of targets ends: {name}{}",
            row("L3")
        )
    };
    let rows = [
        (
            format!("x: {names}\n\n{spelled}/spdk/version.h:\n"),
            behind(""),
        ),
        (
            format!("{unread} y x: {names}\n"),
            format!(
                "header-digest.sh: cc lists no rule of the one target x on its first line: {unread} y x: {names}{}",
                row("L3")
            ),
        ),
        (format!("x: {unread} x: {names}\n"), colon("x:")),
        (
            format!("x: {names} {spelled}/spdk/version.h:\n"),
            colon(&format!("{spelled}/spdk/version.h:")),
        ),
    ];
    for (listing, reason) in rows {
        written(&lane.path("listing"), &listing);
        let step = digested(&lane, &krate, None, &install);
        refused(&step, &reason);
        assert_eq!(step.stdout, "", "{listing:?}: {}", step.stderr);
    }
    written(&lane.path("listing"), format!("x: {names}\n"));
    let step = digested(&lane, &krate, None, &install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["rte_config.h", "spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
}

/// An install that moved keeps its digest where the path it moved to holds a colon, and a
/// header of the compiler's under such a path stops no digest: row L3 of the script's table
/// judges a word that ends in a colon and no colon inside a name. Two installs hold the same
/// headers, each naming its own prefix, the first under `first` and the second under `sdk:v2`.
/// With the host's `cc` the second digests as the first where the call names the two prefixes,
/// the value computed here from the first's files. A stand-in driver then lists the second's
/// headers and among them a header under `/usr/lib/gcc:11`, outside the root: the digest is
/// the same. A script that refused each listed name that holds a colon, as Make would part it
/// there, turns both installs away.
#[test]
fn an_install_that_moved_under_a_path_that_holds_a_colon_keeps_its_digest() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let (first, second) = (lane.path("first"), lane.path("sdk:v2"));
    let (to, from) = (shown(&first), second.display().to_string());
    for (install, prefix) in [(&first, &to), (&second, &from)] {
        let root = plain_install(install);
        written(&root.join("rte_build_config.h"), build_config(prefix, ""));
    }
    let record = summed(&first, None);
    assert_eq!(digest(&lane, &krate, None, &first), record);
    assert_ne!(
        summed(&second, None),
        record,
        "the two installs' raw headers digest alike, so they name no prefix"
    );
    let moved = digest(&lane, &krate, Some([&from, &to]), &second);
    assert_eq!(moved, record);
    stand_in_driver(&lane, GCC_BANNER);
    written(
        &lane.path("listing"),
        format!(
            "x: native/bindings.h {from}/include/rte_config.h /usr/lib/gcc:11/include/stddef.h \\\n {from}/include/rte_build_config.h {from}/include/spdk/version.h\n"
        ),
    );
    let listed = digest(&lane, &krate, Some([&from, &to]), &second);
    assert_eq!(listed, record);
}

/// `padded` is a listing of exactly `length` bytes in GCC's form: the rule's first line, which
/// names `forced`, lines
/// that each name `header` once more behind a continuation, and a last line that names one file
/// outside every root, as long as the count needs.
fn padded(forced: &str, header: &str, length: usize) -> String {
    let first = format!("x: native/bindings.h {forced} \\\n");
    let line = format!(" {header} \\\n");
    let lines = (length - first.len() - 4) / line.len();
    let fill = length - first.len() - lines * line.len() - 3;
    let listing = format!("{first}{} /{}\n", line.repeat(lines), "f".repeat(fill));
    assert_eq!(listing.len(), length, "the listing holds the bytes asked");
    listing
}

/// The digest script reads a listing of at most one mebibyte. The stand-in driver prints a
/// listing in GCC's form of one byte more, which names the install's forced file and one header
/// of the root many times: the
/// script exits 1, prints no digest and names the bound and its row, where a script that read
/// the listing whole would print the two headers' digest. A listing of exactly the bound is read
/// and gives the digest computed here. The count gives each line its line feed (row L2): the
/// first listing without its last line feed holds the bound's bytes and is refused as it was,
/// and the second without its last line feed is read.
#[test]
fn a_listing_above_one_mebibyte_is_refused_and_one_of_the_bound_is_read() {
    const LISTING_BYTES_MAX: usize = 1 << 20;
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    stand_in_driver(&lane, GCC_BANNER);
    let forced = format!("{}/rte_config.h", shown(&root));
    let header = format!("{}/spdk/version.h", shown(&root));
    let above = padded(&forced, &header, LISTING_BYTES_MAX + 1);
    for listing in [above.as_str(), above.trim_end_matches('\n')] {
        written(&lane.path("listing"), listing);
        let step = digested(&lane, &krate, None, &install);
        refused(
            &step,
            &format!(
                "header-digest.sh: cc lists more than 1048576 bytes{}",
                row("L2")
            ),
        );
        assert_eq!(step.stdout, "", "{}", step.stderr);
    }
    let within = padded(&forced, &header, LISTING_BYTES_MAX);
    let listed = stream_of(&root, &["rte_config.h", "spdk/version.h"]);
    for listing in [within.as_str(), within.trim_end_matches('\n')] {
        written(&lane.path("listing"), listing);
        let step = digested(&lane, &krate, None, &install);
        assert_eq!(step.code, Some(0), "{}", step.stderr);
        assert_eq!(step.stdout, format!("{listed}\n"));
    }
}

/// The listing ends with its rule's last line, which row L4 of the script's table states, and
/// the case holds the script to that row for two lines: the stand-in driver prints the rule and
/// behind it a blank line, and then a second rule whose prerequisite is a file of the root that
/// nothing includes. The script exits 1 for each, prints no digest and names the row and the
/// line; without the row it would pass the first over and hash the second's file. The rule
/// alone gives the digest computed here.
#[test]
fn a_line_behind_the_end_of_the_listing_s_rule_is_refused() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    stand_in_driver(&lane, GCC_BANNER);
    written(&root.join("unread.h"), "#define UNREAD 1\n");
    let spelled = shown(&root);
    let rule =
        format!("x: native/bindings.h \\\n {spelled}/rte_config.h {spelled}/spdk/version.h\n");
    let second = format!("y: {spelled}/unread.h");
    for line in ["", second.as_str()] {
        written(&lane.path("listing"), format!("{rule}{line}\n"));
        let step = digested(&lane, &krate, None, &install);
        refused(&step, &behind(line));
        assert_eq!(step.stdout, "", "{line:?}: {}", step.stderr);
    }
    written(&lane.path("listing"), &rule);
    let step = digested(&lane, &krate, None, &install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["rte_config.h", "spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
}

/// Each line GCC writes behind the rule's first opens with a space (row L4 of the script's
/// table). The stand-in driver prints the rule with the
/// second line's space left out, so that the header's name opens the line: the script exits 1,
/// prints no digest and names the line and the row, where a script that read the listing's names
/// would print the digest of its two headers. The rule as GCC writes it gives that digest,
/// computed here.
#[test]
fn a_line_behind_the_first_that_opens_with_no_space_is_refused() {
    let lane = Lane::new();
    let krate = digest_crate(&lane);
    let install = lane.path("first");
    let root = plain_install(&install);
    stand_in_driver(&lane, GCC_BANNER);
    let spelled = shown(&root);
    let first = format!("x: native/bindings.h {spelled}/rte_config.h \\\n");
    written(
        &lane.path("listing"),
        format!("{first}{spelled}/spdk/version.h\n"),
    );
    let step = digested(&lane, &krate, None, &install);
    refused(
        &step,
        &format!(
            "header-digest.sh: cc lists a line behind the first that opens with no space: {spelled}/spdk/version.h{}",
            row("L4")
        ),
    );
    assert_eq!(step.stdout, "", "{}", step.stderr);
    written(
        &lane.path("listing"),
        format!("{first} {spelled}/spdk/version.h\n"),
    );
    let step = digested(&lane, &krate, None, &install);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let listed = stream_of(&root, &["rte_config.h", "spdk/version.h"]);
    assert_eq!(step.stdout, format!("{listed}\n"));
}
