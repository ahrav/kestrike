//! Cases of the native install script `crates/spdk-sys/native/install.sh` and of the lineage check
//! of the lane's `preflight`. Each case builds a stand-in install under a [`Lane`]'s scratch
//! directory. A start of the install script's `measure` takes the test process's own environment
//! through [`bounded`], and so do `cc`, `ar` and `uname`, except that `measure`, `cc` and `ar` get
//! `TMPDIR` naming the lane's `tmp`; every other start of the install script
//! or of the lane script takes the lane's environment through [`Lane::run`] or
//! [`Lane::run_within`]. The cases need `cc`, `ar`, `readelf` and `nproc` on `PATH`, and each
//! record's target line names the machine `uname -m` prints. The lineage case also needs the
//! pinned toolchain, with which the checkout's launcher builds the tool `lane-read` that the
//! lane's `preflight` starts. In the lineage, build and record cases
//! [`stand_in_pkg_config`] panics unless the install path is a shell word of ASCII letters, ASCII
//! digits and `_@%+=:,./-`, because the stand-in `pkg-config` prints that path bare and both
//! scripts split its flags on whitespace. The case of `record`'s scratch steps puts a stand-in
//! `mktemp` ahead of the one on `PATH`, and the case of the default ACL starts `setfacl`.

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
    let krate = lane.path("crates/spdk-sys");
    made(&krate.join("native/patches"));
    copied(&top().join(INSTALL), &krate.join("native/install.sh"));
    made(&lane.path("scripts"));
    linked(
        &top().join("scripts/tool.sh"),
        &lane.path("scripts/tool.sh"),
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

fn patch_set(patches: &[(&str, &str)]) -> String {
    let line = |(name, contents): &(&str, &str)| {
        format!("{}  patches/{name}\n", hexdigest(contents.as_bytes()))
    };
    let listing: String = patches.iter().map(line).collect();
    hexdigest(listing.as_bytes())
}

/// The one patch `preflight_in` writes under `native/patches/` for the patch-set row.
const PATCH: &str = "--- a\n+++ b\n";

/// `preflight_in` removes `root` and `evidence` of `lane`, makes the root again and runs
/// `bash scripts/rust-lane.sh preflight` there with `STUB_EXIT=0` under [`PREFLIGHT`]. The root
/// holds a copy of the checkout's lane script, links to the checkout's test inventory and install
/// script, the output `o`, `native/patches/0001-fix.patch` holding `patch` where it is `Some`, and
/// one install record `stub`: the target line of `machine` with [`FLAGS`], the `Header digest:` line,
/// `Output: o`, then `lineage`. The lane's `GITHUB_OUTPUT` names `github-output` in the scratch
/// directory. Under `STUB_EXIT=0` the stand-in Cargo lists no registry test, so a run whose lineage
/// check passes exits 1 and writes `failure.txt`. `preflight_in` returns the run, the record and
/// the evidence directory.
fn preflight_in(
    lane: &Lane,
    machine: &str,
    lineage: &str,
    patch: Option<&str>,
) -> (Run, PathBuf, PathBuf) {
    preflight_under(lane, machine, lineage, patch, &[])
}

fn preflight_under(
    lane: &Lane,
    machine: &str,
    lineage: &str,
    patch: Option<&str>,
    pins: &[(&str, &str)],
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
    if let Some(patch) = patch {
        made(&native.join("patches"));
        written(&native.join("patches/0001-fix.patch"), patch);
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
        .env("STUB_ENV_DUMP", lane.path("cargo-env"))
        .env("GITHUB_OUTPUT", lane.path("github-output"))
        .envs(pins.iter().copied());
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

/// The lane exports the digest of `measurement`'s `Archive: ` rows as `SPDK_SYS_ARCHIVES`.
fn linked_digest(measurement: &str) -> String {
    let rows = measurement
        .lines()
        .filter(|line| line.starts_with("Archive: "));
    let rows: String = rows.map(|row| format!("{row}\n")).collect();
    assert!(!rows.is_empty(), "{measurement}");
    hexdigest(rows.as_bytes())
}

struct Measured {
    lane: Lane,
    machine: String,
    measure: String,
    lineage: String,
}

fn measured_install(archives: &[&str]) -> Measured {
    let lane = Lane::new();
    stand_in_install(&lane, archives);
    stand_in_pkg_config(&lane);
    recorded_inputs(&lane.path("install"));
    let measure = lineage_of(&lane, &top().join(INSTALL));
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
    let lineage = format!("Source: SPDK {spdk} DPDK {dpdk}\n{}", inputs_of(&measure));
    let inputs = bytes(&lane.path("install/share/spdk-sys/build-inputs.txt"));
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
        ("the patch set", lineage.clone(), Some(PATCH), stale),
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
    let patches = format!("Patches: {}", patch_set(&[("0001-fix.patch", PATCH)]));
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
    let exported = |row: &str, linked: &str| {
        let (step, _, evidence) = preflight_in(lane, machine, lineage, None);
        let failure = kept(&evidence.join("failure.txt"), &step, row);
        assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
        let started = read(&lane.path("cargo-env"));
        let exported = format!("SPDK_SYS_ARCHIVES={linked}\n");
        assert!(
            started.contains(&exported),
            "{row}: the lane's cargo starts without the digest {linked} of the measured Archive \
             rows: {started}"
        );
        hexdigest(&bytes(&evidence.join("native-archives.txt")))
    };
    let linked = linked_digest(&set.measure);
    let archives = exported("as measured", &linked);
    rebuilt(lane, &lane.path("install/lib/libisal.a"));
    let bundled = linked_digest(&lineage_of(lane, &top().join(INSTALL)));
    assert_ne!(bundled, linked, "the rebuilt libisal.a hashes as the first");
    let listed = exported("a rebuilt bundled archive", &bundled);
    assert_eq!(listed, archives, "native-archives.txt lists libisal.a");
    rebuilt(lane, &lane.path("install/lib/librte_eal.a"));
    let relinked = linked_digest(&lineage_of(lane, &top().join(INSTALL)));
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
        "pkgconfig".to_owned(),
        format!("{absolute}:pkgconfig"),
        format!("{absolute}:"),
        String::new(),
    ] {
        let metadata = [("SPDK_PKG_CONFIG_PATH", value.as_str())];
        let (step, _, evidence) = preflight_under(lane, machine, lineage, None, &metadata);
        assert_eq!(step.code, Some(1), "{value:?}: {}", step.stderr);
        let failure = kept(&evidence.join("failure.txt"), &step, &value);
        let reason = format!(
            "SPDK_PKG_CONFIG_PATH is `{value}`; each of its entries must be an absolute path"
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
        stand_in_install(lane, &ARCHIVES);
        stand_in_pkg_config(lane);
        let install = lane.path("install");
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
        command
            .arg(&self.install)
            .arg("--target-arch=stub")
            .env("SPDK_PKG_CONFIG_PATH", self.used.join("lib/pkgconfig"))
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
    let patches = format!("Patches: {}", patch_set(&[("0001-fix.patch", PATCH)]));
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
        ("SPDK_COMMIT", rig.spdk.as_str()),
        ("DPDK_COMMIT", rig.dpdk.as_str()),
    ];
    let (step, record, evidence) = preflight_under(&lane, &rig.machine, &built, Some(PATCH), &pins);
    let failure = kept(&evidence.join("failure.txt"), &step, "part 0xd84");
    assert!(!failure.contains("lineage"), "{failure}{}", step.stderr);
    let native = kept(&evidence.join("native.txt"), &step, "part 0xd84");
    let line = format!("- install record lineage {}", hexdigest(&bytes(&record)));
    assert!(native.contains(&line), "{native}");
    let measured = lineage_of(&lane, &rig.krate.join("native/install.sh"));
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
    let digest = patch_set(&names.map(|name| (name, name)));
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
    stand_in_install(&lane, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let script = krate.join("native/install.sh");
    recorded_inputs(&lane.path("install"));
    let recorded = lineage_of(&lane, &script);
    assert!(!recorded.contains("Build inputs: stale"), "{recorded}");
    let failing = "#!/usr/bin/env bash\nPATH=${PATH#*:} tr \"$@\"\nexit 1\n";
    let failing = stand_in(&lane, "failing-tr", "tr", failing, &[]);
    let failing = failing.to_str().expect("PATH is UTF-8");
    let step = measured(&lane, &script, &[("PATH", failing)]);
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
        stand_in_install(&lane, &ARCHIVES);
        stand_in_pkg_config(&lane);
        let krate = scratch_crate(&lane);
        let machine = machine();
        let record = stub_record(&krate, &machine);
        let head = record_head(&machine, HEADER_DIGEST);
        written(&record, format!("{head}{OLD}{}", Self::gone()));
        let install = lane.path("install");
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
        let mut command = self.lane.command("bash");
        command
            .arg(&self.script)
            .arg("record")
            .arg(&self.install)
            .env("SPDK_PKG_CONFIG_PATH", self.install.join("lib/pkgconfig"));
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
        let measure = lineage_of(&self.lane, &self.script);
        written(&self.build(), format!("{}\n{measure}", self.source()));
        measure
    }

    fn generated(&self) -> Vec<OsString> {
        entries(&self.krate.join("src/generated"))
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
         the digest covers rte_build_config.h, which names the install's prefix, so only a build \
         at the record's standing prefix matches; run regenerate.sh against this install, then \
         install.sh record"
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
    let mut command = lane.command("bash");
    command
        .arg(script)
        .arg("record")
        .arg(install)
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
        [OsString::from("installs")],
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

#[test]
fn record_refuses_a_record_that_holds_a_field_behind_a_carriage_return() {
    let recorder = Recorder::new();
    recorder.receipt();
    for ahead in ["Note: n", "Source: SPDK old DPDK old", "Patches: old"] {
        let kept = format!("{}{ahead}\r{}", recorder.head, Recorder::gone());
        written(&recorder.record, kept);
        recorder.refused_keeping("field behind a carriage return, where its readers start a line");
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
        [OsString::from("installs")],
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
    stand_in_install(&lane, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let script = krate.join("native/install.sh");
    let lib = lane.path("install/lib");
    for (name, fifo) in [("libspdk_fifo.a", true), ("librte_dir.a", false)] {
        let entry = lib.join(name);
        match fifo {
            true => drop(ran("mkfifo", &[entry.as_os_str()], None)),
            false => made(&entry),
        }
        let step = measured(&lane, &script, &[]);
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
    stand_in_install(&lane, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let script = krate.join("native/install.sh");
    let lib = lane.path("install/lib");
    let escaped = lib.join("librte_b\\s.a");
    copied(&lib.join("librte_eal.a"), &escaped);
    let step = measured(&lane, &script, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let row = format!(
        "Archive: \\{}  librte_b\\\\s.a\n",
        hexdigest(&bytes(&escaped))
    );
    assert!(step.stdout.contains(&row), "{}", step.stdout);
    fs::remove_file(&escaped).unwrap_or_else(|error| panic!("{}: {error}", escaped.display()));
    let returned = lib.join("librte_c\rr.a");
    copied(&lib.join("librte_eal.a"), &returned);
    let step = measured(&lane, &script, &[]);
    assert_eq!(step.code, Some(1), "{}", step.stdout);
    assert_eq!(step.stdout, "");
    let reason = "holds the entry `librte_c\\rr.a`, whose name holds a carriage return";
    assert!(step.stderr.contains(reason), "{}", step.stderr);
}

#[test]
fn record_stops_at_a_failed_scratch_step_of_its_own() {
    let lane = Lane::new();
    stand_in_install(&lane, &ARCHIVES);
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
    let measure = lineage_of(&lane, &script);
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
        let mut command = lane.command("bash");
        command
            .arg(&script)
            .arg("record")
            .arg(&install)
            .env("SPDK_PKG_CONFIG_PATH", install.join("lib/pkgconfig"))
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
/// is absent.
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
    stand_in_install(&lane, &ARCHIVES);
    let krate = scratch_crate(&lane);
    let patches = krate.join("native/patches");
    written(&patches.join("0002-readable.patch"), PATCH);
    let script = krate.join("native/install.sh");
    let step = measured(&lane, &script, &[]);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let readable = ("0002-readable.patch", PATCH);
    let line = format!("Patches: {}\n", patch_set(&[readable]));
    assert!(step.stdout.starts_with(&line), "{}", step.stdout);
    let step = measured(&lane, &script, &[("CDPATH", ".")]);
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
        let step = measured(&lane, &script, &[]);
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
    let step = measured(&lane, &script, &[("LC_ALL", "en_US.UTF-8")]);
    assert_eq!(step.code, Some(0), "named patches: {}", step.stderr);
    let ordered = [(spaced[0], spaced[0]), readable, (spaced[1], spaced[1])];
    let line = format!("Patches: {}\n", patch_set(&ordered));
    assert!(step.stdout.starts_with(&line), "{}", step.stdout);
    removed(&patches);
    for (name, layout) in [("absent", None), ("a file", Some(PATCH))] {
        if let Some(contents) = layout {
            written(&patches, contents);
        }
        let step = measured(&lane, &script, &[]);
        assert_eq!(step.code, Some(1), "{name}: {}", step.stdout);
        assert_eq!(step.stdout, "", "{name}");
        let reason = format!("native-install: {} cannot be listed: ", physical.display());
        assert!(step.stderr.contains(&reason), "{name}: {}", step.stderr);
        assert!(step.stderr.contains(&unread), "{name}: {}", step.stderr);
    }
}
