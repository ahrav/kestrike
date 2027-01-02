use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::string::{String, ToString};
use std::vec::Vec;

use crate::select::{
    Held, INCLUDE_ROOT, Install, LOCK, LOCK_WAIT, OUTPUTS, agreed, bindings_only, created,
    digest_words, flags_line, include_root, install_patches, matching, names, normalized, opened,
    prefixes, record_directory, record_file, recorded, recorded_sanitizer, repeats, sanitizer,
    shared, states,
};

const X86: &str = "x86_64-unknown-linux-gnu";
const NATIVE: &str = "x86_64-unknown-linux-gnu-native";
const NATIVE_ASAN: &str = "x86_64-unknown-linux-gnu-native-asan";
const GRAVITON4_ASAN: &str = "aarch64-unknown-linux-gnu-neoverse-v2-asan";
const PORTABLE: &str = "x86_64-unknown-linux-gnu-x86-64-v2";
const PORTABLE_ASAN: &str = "x86_64-unknown-linux-gnu-x86-64-v2-asan";
const ARM: &str = "aarch64-unknown-linux-gnu";
const GRAVITON3: &str = "aarch64-unknown-linux-gnu-neoverse-v1";
const GRAVITON4: &str = "aarch64-unknown-linux-gnu-neoverse-v2";

/// The install records the repository ships, in the byte order of their names, each with the
/// prefix its target line was taken at: the include root of the record's first line without the
/// final `/include`, read from that line by hand. A checkout may hold further records, which
/// `regenerate.sh` writes for an install that none of these serves.
const SHIPPED: [(&str, &str); 7] = [
    (GRAVITON3, "/usr/local"),
    (GRAVITON4, "/usr/local"),
    (GRAVITON4_ASAN, "/opt/spdk-v25.05.1-asan"),
    (NATIVE, "/usr/local"),
    (NATIVE_ASAN, "/opt/spdk-v25.05.1-asan"),
    (PORTABLE, "/opt/spdk-v25.05.1-x86-64-v2"),
    (PORTABLE_ASAN, "/opt/spdk-v25.05.1-asan"),
];

fn flags(include: &str, march: &str) -> Vec<String> {
    [include, "-include", "rte_config.h", march, "-mrtm"]
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn installs() -> Vec<Install> {
    recorded(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generated")).unwrap()
}

/// The record of `installs` under each name of [`SHIPPED`], in that order. A set that lacks one
/// fails the calling case by the record's name.
fn shipped_of(installs: &[Install]) -> Vec<Install> {
    let held = |shipped: &str| installs.iter().find(|install| name(install) == shipped);
    SHIPPED
        .iter()
        .map(|(shipped, _)| match held(shipped) {
            Some(install) => install.clone(),
            None => std::panic!("the set holds no shipped record {shipped}"),
        })
        .collect()
}

/// The checkout's record of each name of [`SHIPPED`], in that order.
fn shipped() -> Vec<Install> {
    shipped_of(&installs())
}

fn name(install: &Install) -> String {
    install
        .record
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// The names of the shipped records that an install of `target`, `sanitizer` and `cflags`
/// selects. The selection cases below state what the shipped inventory serves, so a record that
/// a checkout holds beside it changes none of them.
fn selected(target: &str, sanitizer: Option<&str>, cflags: &[String]) -> Vec<String> {
    matching(&flags_line(target, sanitizer, cflags), &shipped())
        .into_iter()
        .map(name)
        .collect()
}

/// The names that Git tracks under `src/generated/installs` are the seven of [`SHIPPED`], as a
/// set: the shipped inventory is closed. The case asks Git for the index of the checkout the
/// crate stands in and reads no directory. A record that a builder's `regenerate.sh` wrote
/// into the checkout and that no commit holds passes, and an eighth record that a commit
/// carries fails, as a shipped record that a commit lost does. The cases on what the shipped
/// inventory serves read the shipped names out of whatever the directory holds, so each of
/// them passes a tracked eighth record.
///
/// The case holds where Git lists a tracked file of the directory. Where it lists none, it
/// has looked at nothing: on a host with no `git`, in a tree that stands in no repository, as
/// a copy that `git archive` wrote, in a repository that refuses the listing, and in one that
/// tracks no file of the directory. It then says so in one line on standard error, which
/// names the cause, and passes, as every other case of the crate passes in such a tree; it
/// fails with that line where `KESTRIKE_REQUIRE_BODY` asks for the case's body.
#[test]
fn git_tracks_the_seven_shipped_install_records_and_no_other() {
    const INSTALLS: &str = "src/generated/installs/";
    let unlooked = |why: String| {
        let line = std::format!(
            "not run: {why}, so the names that Git tracks under {INSTALLS} were not compared \
             with the seven shipped ones"
        );
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "{line}"
        );
        std::eprintln!("{line}");
    };
    let listed = Command::new("git")
        .args(["ls-files", "-z", "--", INSTALLS])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output();
    let listed = match listed {
        Ok(listed) if listed.status.success() => listed,
        Ok(listed) => {
            let said = String::from_utf8_lossy(&listed.stderr);
            let said = said.lines().next().unwrap_or_default();
            return unlooked(std::format!(
                "`git ls-files` ended at {}: {said}",
                listed.status
            ));
        }
        Err(error) => return unlooked(std::format!("`git` did not start: {error}")),
    };
    let tracked: BTreeSet<String> = listed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| {
            let path = String::from_utf8_lossy(path);
            let name = path.strip_prefix(INSTALLS);
            name.expect("a path under the directory").to_string()
        })
        .collect();
    if tracked.is_empty() {
        return unlooked("Git tracks no file of the directory here".to_string());
    }
    let shipped: BTreeSet<String> = SHIPPED.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(tracked, shipped);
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

#[test]
fn a_record_states_the_sanitizer_its_target_line_was_formed_with() {
    let installs = shipped();
    let sanitized: Vec<(String, &str)> = installs
        .iter()
        .filter_map(|install| Some((name(install), recorded_sanitizer(install)?)))
        .collect();
    assert_eq!(
        sanitized,
        [
            (GRAVITON4_ASAN.to_string(), "address"),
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
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(compiled_build_script).clone()
}

fn compiled_build_script() -> PathBuf {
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

/// `script` run as cargo runs it for a bindings-only build of `record` in the crate directory
/// `krate`, for an x86-64 target on an aarch64 host.
fn bindings_only_run(script: &Path, record: &str, krate: &Path) -> std::process::Output {
    let out = crate::generators_tests::scratch("bindings-only-out");
    let run = Command::new(script)
        .current_dir(krate)
        .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
        .env("OUT_DIR", &out)
        .env("SPDK_SYS_BINDINGS_ONLY", record)
        .env("TARGET", X86)
        .env("HOST", "aarch64-unknown-linux-gnu")
        .output()
        .unwrap();
    std::fs::remove_dir_all(&out).unwrap();
    run
}

/// The lines `script` hands cargo under a bindings-only build of `record`,
/// run as cargo runs it for an x86-64 target on an aarch64 host.
fn bindings_only_lines(script: &Path, record: &str) -> Vec<String> {
    let run = bindings_only_run(script, record, Path::new(env!("CARGO_MANIFEST_DIR")));
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{record} is read:\n{stderr}");
    let stdout = String::from_utf8(run.stdout).unwrap();
    stdout.lines().map(ToString::to_string).collect()
}

/// A bindings-only build of an ASan record hands cargo the sanitizer's cfg
/// and probe flag, as that record's own build does, and a build of a record
/// with no sanitizer hands it neither. Each links the one library that does
/// not exist and searches no install, so it hands the library the commit's
/// patch set and no install's.
#[test]
fn a_bindings_only_build_emits_the_sanitizer_cfg_of_an_asan_record_alone() {
    const CFG: &str = "cargo::rustc-cfg=spdk_sys_asan";
    const PROBE: &str = "cargo::rustc-env=SPDK_SYS_PROBE_FLAGS=--target=x86_64-unknown-linux-gnu";
    const LIBRARY: &str = "cargo::rustc-link-lib=static=spdk_sys_bindings_only";
    let committed = std::format!(
        "cargo::rustc-env=SPDK_SYS_COMMIT_PATCHES={}",
        crate::COMMIT_PATCHES
    );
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
        let patches = "cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES=";
        assert!(
            holds(&lines, patches) && holds(&lines, &committed),
            "{lines:?}"
        );
    }
}

/// A record as `regenerate.sh` writes it beside the shipped ones, for an install of Neoverse N1,
/// a core that no shipped record names: its name and its three lines, written out by hand. Its
/// name sorts ahead of every shipped one and its prefix is none of theirs.
const EIGHTH: (&str, &str) = (
    "aarch64-unknown-linux-gnu-neoverse-n1",
    "Target: aarch64-unknown-linux-gnu. Flags: -I/opt/spdk-n1/include -include rte_config.h \
     -mcpu=neoverse-n1 -Inative\nHeader digest: \
     1111111111111111111111111111111111111111111111111111111111111111\nOutput: \
     0123456789abcdef\n",
);

/// The directory of the checkout's shipped install records.
fn shipped_installs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generated/installs")
}

/// The file at `path`, a shipped install record or a patch of the checkout, opened as the
/// build opens it, through [`crate::select::regular`]: the open does not wait at a FIFO, and
/// an entry that is no regular file is refused by its path ahead of any read. A case reads a
/// file of the checkout through this descriptor, so a FIFO with no writer under a record's or
/// a patch's name fails the case and does not hold it.
fn checked(path: &Path) -> Result<std::fs::File, String> {
    match crate::select::regular(path) {
        Ok(Some(opened)) => Ok(opened),
        Ok(None) => Err(std::format!("{} is no regular file", path.display())),
        Err(error) => Err(std::format!("{}: {error}", path.display())),
    }
}

/// The bytes of the checkout's file at `path`, read through [`checked`].
fn checked_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let read = std::io::Read::read_to_end(&mut checked(path)?, &mut bytes);
    read.map(|_| bytes)
        .map_err(|error| std::format!("{}: {error}", path.display()))
}

/// The text of the checkout's file at `path`, read through [`checked`].
#[track_caller]
fn checked_text(path: &Path) -> String {
    String::from_utf8(checked_bytes(path).unwrap()).unwrap()
}

/// The records of the scratch tree `root`, read as the build reads the checkout's: a copy of
/// each shipped record of `checkout` under its name, and beside them each record of `more`, a
/// name and a text. A copy is the record's bytes, read through [`checked`] and written to a
/// new file, so it takes no permission bit of its source.
fn scratch_set(checkout: &Path, root: &Path, more: &[(&str, &str)]) -> Vec<Install> {
    let installs = root.join("installs");
    std::fs::create_dir_all(&installs).unwrap();
    for (shipped, _) in SHIPPED {
        let bytes = checked_bytes(&checkout.join(shipped)).unwrap();
        std::fs::write(installs.join(shipped), bytes).unwrap();
    }
    for (name, text) in more {
        std::fs::write(installs.join(name), text).unwrap();
    }
    recorded(root).unwrap()
}

/// The name of the duplicate record of [`with_duplicate`], which sorts between the shipped
/// AArch64 records and the x86-64 ones.
const COPY: &str = "copy";

/// A set of eight records in a directory of its own under `root`: the seven shipped records of
/// `checkout` and [`COPY`], whose bytes are the first shipped record's with the include root
/// alone replaced, so its header digest and its output are the shipped record's own.
fn with_duplicate(checkout: &Path, root: &Path) -> Vec<Install> {
    let (first, prefix) = SHIPPED[0];
    let shipped = checked_text(&checkout.join(first));
    let include = std::format!("-I{prefix}/include");
    let moved = shipped.replacen(&include, "-I/elsewhere/include", 1);
    assert_ne!(moved, shipped, "{first} names the include root {include}");
    scratch_set(checkout, &root.join("duplicate"), &[(COPY, &moved)])
}

/// The two sets that each case on the shipped inventory reads: every record of the checkout,
/// and a scratch set under `tree` of the seven shipped records with [`EIGHTH`] beside them,
/// eight records by the names written out here. A case that held a set by its count, or the
/// shipped records by their places in the sorted list, passes on a checkout of the shipped
/// seven and fails on the second set.
fn sets(tree: &Tree) -> [Vec<Install>; 2] {
    let eight = scratch_set(&shipped_installs(), &tree.0, &[EIGHTH]);
    let names: Vec<String> = eight.iter().map(name).collect();
    let held = [
        EIGHTH.0,
        GRAVITON3,
        GRAVITON4,
        GRAVITON4_ASAN,
        NATIVE,
        NATIVE_ASAN,
        PORTABLE,
        PORTABLE_ASAN,
    ];
    assert_eq!(names, held);
    [installs(), eight]
}

/// Each record of `installs` that is other than the one record its own target line selects,
/// with the names of the records that line selects.
fn served_twice(installs: &[Install]) -> Vec<(String, Vec<String>)> {
    let selects = |install: &Install| matching(&install.target, installs);
    installs
        .iter()
        .filter(|install| selects(install) != [*install])
        .map(|install| {
            let named = selects(install).into_iter().map(name).collect();
            (name(install), named)
        })
        .collect()
}

/// Every record of a set, a shipped one and one that `regenerate.sh` wrote beside them alike,
/// is the one record its own target line selects, so no two records serve one install, and none
/// holds the include root's placeholder in the place of a path. The case reads the checkout's
/// records and the scratch set of eight: a case that held the checkout to seven records fails
/// on the second.
#[test]
fn no_two_records_name_one_install() {
    let tree = Tree::new("select-unique");
    for installs in sets(&tree) {
        assert_eq!(served_twice(&installs), []);
        for install in &installs {
            assert!(
                !install.target.contains(INCLUDE_ROOT),
                "{} records a real include root",
                install.target
            );
        }
    }
}

/// A record beside the shipped ones, as `regenerate.sh` writes it for a core that no shipped
/// record names, is the one record its own target line selects, and each shipped record is
/// still the one its line selects. A copy of a shipped record under another name and at another
/// include root is a second record of one install: the check of the case above then names both
/// records, each with the two that its line selects, and the build script refuses that install
/// as one of several records. The records are files of a scratch tree, read as the build reads
/// the checkout's. A selection that went by a record's name, or compared the lines with their
/// include roots, selects one where the copy stands, and a check that read the shipped records
/// alone names none. The copy is the eighth record of a set of its own and holds the shipped
/// record's bytes with another include root alone, so the two state one header digest and one
/// output: a selection that took two matches of one digest and one output for one record
/// names no second record here, where the build script refuses the install.
#[test]
fn a_local_record_is_selected_by_its_own_line_and_a_copy_of_a_shipped_one_is_a_second() {
    let tree = Tree::new("select-copy");
    let [_, eight] = sets(&tree);
    let local: Vec<String> = matching(&eight[0].target, &eight)
        .into_iter()
        .map(name)
        .collect();
    assert_eq!(local, [EIGHTH.0]);
    assert_eq!(served_twice(&eight), []);
    let held = with_duplicate(&shipped_installs(), &tree.0);
    let names: Vec<String> = held.iter().map(name).collect();
    let eighth = [
        GRAVITON3,
        GRAVITON4,
        GRAVITON4_ASAN,
        COPY,
        NATIVE,
        NATIVE_ASAN,
        PORTABLE,
        PORTABLE_ASAN,
    ];
    assert_eq!(names, eighth);
    let (first, copy) = (&held[0], &held[3]);
    assert_ne!(copy.target, first.target);
    let stated = |install: &Install| (install.header_digest.clone(), install.output.clone());
    assert_eq!(stated(copy), stated(&shipped()[0]));
    let both = [SHIPPED[0].0, COPY].map(String::from).to_vec();
    assert_eq!(
        served_twice(&held),
        [
            (SHIPPED[0].0.to_string(), both.clone()),
            (COPY.to_string(), both)
        ]
    );
}

/// A case reads a file of the checkout through [`checked`], which refuses an entry that is no
/// regular file without waiting on it: beside a regular record stands a FIFO with no writer
/// under a shipped record's name, and the read gives the record's bytes and refuses the FIFO
/// by its path inside the limit of [`within`]. A read of the path by `std::fs::read` opens the
/// FIFO and waits for a writer that never comes.
#[test]
fn the_read_of_a_checkout_s_file_refuses_a_fifo_with_no_writer_inside_its_limit() {
    let tree = Tree::new("checked-fifo");
    let (record, fifo) = (tree.0.join(EIGHTH.0), tree.0.join(SHIPPED[0].0));
    std::fs::write(&record, EIGHTH.1).unwrap();
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success(), "mkfifo {}", fifo.display());
    let refusal = std::format!("{} is no regular file", fifo.display());
    let [read, refused] = within(move || [checked_bytes(&record), checked_bytes(&fifo)]);
    assert_eq!(read, Ok(EIGHTH.1.as_bytes().to_vec()));
    assert_eq!(refused, Err(refusal));
}

/// A scratch set and its duplicate are made from records of mode 0444: the set holds the seven
/// shipped names, and the duplicate stands beside them in a directory of its own with both
/// names for both rows. A set whose copies `std::fs::copy` made takes mode 0444 from each
/// source, and a duplicate's set written over those copies is refused at the first of them
/// for a caller that is not root.
#[test]
fn a_set_and_its_duplicate_are_made_from_read_only_records() {
    let tree = Tree::new("select-read-only");
    let checkout = tree.0.join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    for (shipped, _) in SHIPPED {
        let bytes = checked_bytes(&shipped_installs().join(shipped)).unwrap();
        std::fs::write(checkout.join(shipped), bytes).unwrap();
        set_mode(&checkout.join(shipped), 0o444);
    }
    let seven = scratch_set(&checkout, &tree.0, &[]);
    let names: Vec<String> = seven.iter().map(name).collect();
    assert_eq!(names, SHIPPED.map(|(shipped, _)| shipped));
    let both = [SHIPPED[0].0, COPY].map(String::from).to_vec();
    assert_eq!(
        served_twice(&with_duplicate(&checkout, &tree.0)),
        [
            (SHIPPED[0].0.to_string(), both.clone()),
            (COPY.to_string(), both)
        ]
    );
}

/// A set holds each shipped record under its name, and the sanitized ones among them are the
/// three that state the address sanitizer in their target lines, in the checkout and in the
/// scratch set of eight alike.
#[test]
fn the_checkout_holds_each_shipped_record_and_three_of_them_are_sanitized() {
    let tree = Tree::new("select-inventory");
    for installs in sets(&tree) {
        let asan: Vec<_> = shipped_of(&installs)
            .iter()
            .filter(|install| install.target.contains(" Sanitizer: address. "))
            .map(name)
            .collect();
        assert_eq!(asan, [GRAVITON4_ASAN, NATIVE_ASAN, PORTABLE_ASAN]);
    }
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

/// The build and `native/install.sh` read one normalized text from one target line: `normalized`
/// and `install.sh normalize` are given the same lines, and each gives the text written out here.
/// Both replace the line's first `-I` token other than `-Inative` by the stand-in for the include
/// root and keep every other token as written. A second include root behind the first stays, so
/// two lines that differ in it stay apart, an `-Inative` ahead of the include root is no include
/// root, and a line that names no include root stays whole. The script's `record` and the lane
/// compare target lines in this form, and the word `digest-prefixes` of the tool `native-install`
/// reads a record's include root for `record` by the same test of a word.
#[test]
fn the_build_and_the_install_script_normalize_one_target_line_alike() {
    let rows = [
        (
            "Target: x. Flags: -I/a/include -include rte_config.h -Inative",
            "Target: x. Flags: -I<includedir> -include rte_config.h -Inative",
        ),
        (
            "Target: x. Flags: -Inative -I/a/include -I/b/include",
            "Target: x. Flags: -Inative -I<includedir> -I/b/include",
        ),
        ("Target: x. Flags: -Inative", "Target: x. Flags: -Inative"),
    ];
    for (line, expected) in rows {
        assert_eq!(normalized(line), expected, "{line}");
    }
    let run = Command::new("bash")
        .arg(script())
        .arg("normalize")
        .args(rows.map(|(line, _)| line))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "install.sh normalize: {stderr}");
    let printed = String::from_utf8(run.stdout).unwrap();
    assert!(printed.ends_with('\n'), "{printed:?}");
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines, rows.map(|(_, expected)| expected));
}

/// The header digest is taken with the install's prefix replaced by the record's where each of
/// the two include roots is its prefix and `/include`, and of the raw bytes otherwise: an install
/// whose metadata names another directory than its include root's parent, that parent with a
/// slash behind it or none, and a record whose include root ends in another name, ends in a slash
/// or is absent, give no prefixes. The record's include root is its line's first `-I` token other
/// than `-Inative`, also where a later token ends in `/include` and the first does not. A prefix
/// is its include root without the final `/include` and nothing else: a record's root and an
/// install's that hold `/include` ahead of their last name give the whole path ahead of the last,
/// a record's root that holds `-I` inside a name keeps every byte behind the token's first two,
/// and an install at the root, whose prefix is empty and whose include root is `/include`, gives
/// that empty prefix and the words that name it. Each
/// shipped record's include root gives the prefix [`SHIPPED`] states beside its name, the one it
/// was taken at, so an install at that prefix is digested with two equal prefixes. The words the build script hands the digest script
/// ahead of the install's flags open with `--prefixes`, the install's prefix and the record's, in
/// that order, ahead of the include root, and are the include root alone where the rule gives no
/// prefixes. They are formed from the prefix's one word as the reader of `pkg-config`'s answers
/// gives it; the cases of `answer_tests` hold which answers give a word. The word
/// `digest-prefixes` of the tool `native-install` holds the same rule for
/// `native/install.sh record`, on the bytes `record` hands it; the case below gives one table of
/// rows to both holders, and cases of the tools crate hold `record` itself over stand-in
/// installs: `rust_lane_native::an_include_root_that_gives_no_prefix_is_compared_by_its_raw_digest`,
/// a record's root and an install's prefix that give none, and
/// `rust_lane_native::a_record_line_of_several_include_roots_gives_its_first_to_record`.
#[test]
fn an_install_and_a_record_give_their_prefixes_from_include_roots_under_them() {
    let line = |root: &str| flags_line(ARM, None, &flags(root, "-mcpu=neoverse-v2"));
    let local = line("-I/usr/local/include");
    let install = "/opt/spdk/include";
    assert_eq!(
        prefixes("/opt/spdk", install, &local),
        Some(["/opt/spdk", "/usr/local"])
    );
    assert_eq!(
        digest_words("/opt/spdk", install, &local),
        ["--prefixes", "/opt/spdk", "/usr/local", install]
    );
    assert_eq!(digest_words("/opt", install, &local), [install]);
    assert_eq!(
        prefixes("/usr/local", "/usr/local/include", &local),
        Some(["/usr/local", "/usr/local"])
    );
    let after = "Target: x. Flags: -Inative -I/a/include -I/b/include";
    assert_eq!(
        prefixes("/opt/spdk", install, after),
        Some(["/opt/spdk", "/a"])
    );
    let nested = line("-I/srv/include/spdk/include");
    assert_eq!(
        prefixes("/opt/spdk", install, &nested),
        Some(["/opt/spdk", "/srv/include/spdk"])
    );
    let dashed = line("-I/srv/dpdk-Inc/include");
    assert_eq!(
        prefixes("/opt/spdk", install, &dashed),
        Some(["/opt/spdk", "/srv/dpdk-Inc"])
    );
    assert_eq!(
        prefixes("/opt/include/spdk", "/opt/include/spdk/include", &local),
        Some(["/opt/include/spdk", "/usr/local"])
    );
    assert_eq!(prefixes("", "/include", &local), Some(["", "/usr/local"]));
    assert_eq!(
        digest_words("", "/include", &local),
        ["--prefixes", "", "/usr/local", "/include"]
    );
    for prefix in ["/opt", "/opt/spdk/", "/opt/spdk/include", ""] {
        assert_eq!(prefixes(prefix, install, &local), None, "{prefix:?}");
    }
    assert_eq!(prefixes("/opt/spdk", "/opt/spdk/include/", &local), None);
    for recorded in [
        line("-I/usr/local/headers"),
        line("-I/usr/local/xinclude"),
        line("-I/usr/local/include/"),
        "Target: x. Flags: -Inative".to_string(),
        "Target: x. Flags: -I/a/xinclude -I/b/include".to_string(),
    ] {
        assert_eq!(
            prefixes("/opt/spdk", install, &recorded),
            None,
            "{recorded}"
        );
    }
    let tree = Tree::new("select-prefixes");
    for installs in sets(&tree) {
        let shipped = shipped_of(&installs);
        let taken: Vec<(String, &str)> = shipped
            .iter()
            .map(|record| {
                let [_, taken] = prefixes("/opt/spdk", install, &record.target).unwrap();
                (name(record), taken)
            })
            .collect();
        assert_eq!(
            taken,
            SHIPPED.map(|(name, prefix)| (name.to_string(), prefix))
        );
    }
}

/// What the word `digest-prefixes` of the tool `native-install` prints for an include root, a
/// prefix and a record's target line, started through the checkout's launcher as
/// `native/install.sh record` starts it.
fn answered(includedir: &str, prefix: &str, recorded: &str) -> String {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let output = Command::new("bash")
        .arg(launcher)
        .args([
            "native-install",
            "digest-prefixes",
            includedir,
            prefix,
            recorded,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "native-install digest-prefixes {includedir:?} {prefix:?} {recorded:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The prefix rule has two holders: [`prefixes`] for the build script, and the word
/// `digest-prefixes` of the tool `native-install` for `native/install.sh record`. Each row gives
/// one prefix, include root and target line to both, with the record's prefix the rule gives for
/// them or `None`: [`prefixes`] returns the install's prefix and that one, and the word prints
/// `record ` and that one, or `raw`. The rows that give a prefix: an install under another prefix
/// than the record's, one at the record's own, a record taken at the root, whose prefix is the
/// empty one, an install at the root, a line whose `-Inative` stands ahead of two include roots,
/// a record's root and an install's that hold `/include` ahead of their last name, a record's
/// root with `-I` inside a name, and one with a `*` in the place of a name. The rows that give
/// none: an install whose prefix is the directory above its include root's parent, that
/// directory and `/*`, a directory under the parent, the parent with a slash or a space behind
/// it or a space or a line feed ahead of it, the include root itself, or empty; an include root
/// that a slash ends; and a record whose root ends in another name, in another case of `include`
/// or in a slash, is absent, stands behind a first root that gives none, or has a tab and a
/// further word behind it, which both holders read as part of the root.
#[test]
fn the_build_and_the_tool_s_word_give_one_answer_for_each_row_of_the_prefix_rule() {
    let line = |root: &str| flags_line(ARM, None, &flags(root, "-mcpu=neoverse-v2"));
    let local = line("-I/usr/local/include");
    let install = "/opt/spdk/include";
    let rows: [(&str, &str, String, Option<&str>); 26] = [
        ("/opt/spdk", install, local.clone(), Some("/usr/local")),
        (
            "/usr/local",
            "/usr/local/include",
            local.clone(),
            Some("/usr/local"),
        ),
        ("/opt/spdk", install, line("-I/include"), Some("")),
        ("", "/include", local.clone(), Some("/usr/local")),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -Inative -I/a/include -I/b/include".to_string(),
            Some("/a"),
        ),
        (
            "/opt/spdk",
            install,
            line("-I/srv/include/spdk/include"),
            Some("/srv/include/spdk"),
        ),
        (
            "/opt/include/spdk",
            "/opt/include/spdk/include",
            local.clone(),
            Some("/usr/local"),
        ),
        (
            "/opt/spdk",
            install,
            line("-I/srv/dpdk-Inc/include"),
            Some("/srv/dpdk-Inc"),
        ),
        (
            "/opt/spdk",
            install,
            line("-I/srv/*/include"),
            Some("/srv/*"),
        ),
        ("/opt", install, local.clone(), None),
        ("/opt/*", install, local.clone(), None),
        ("/opt/spdk/usr", install, local.clone(), None),
        ("\n/opt/spdk", install, local.clone(), None),
        ("/opt/spdk/", install, local.clone(), None),
        ("/opt/spdk ", install, local.clone(), None),
        (" /opt/spdk", install, local.clone(), None),
        ("/opt/spdk/include", install, local.clone(), None),
        ("", install, local.clone(), None),
        ("/opt/spdk", "/opt/spdk/include/", local.clone(), None),
        ("/opt/spdk", install, line("-I/usr/local/headers"), None),
        ("/opt/spdk", install, line("-I/usr/local/xinclude"), None),
        ("/opt/spdk", install, line("-I/usr/local/INCLUDE"), None),
        ("/opt/spdk", install, line("-I/usr/local/include/"), None),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -Inative".to_string(),
            None,
        ),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -I/a/xinclude -I/b/include".to_string(),
            None,
        ),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -I/a/include\t-mrtm -Inative".to_string(),
            None,
        ),
    ];
    for (prefix, includedir, recorded, record) in rows {
        let row = std::format!("{prefix:?} {includedir:?} {recorded:?}");
        assert_eq!(
            prefixes(prefix, includedir, &recorded),
            record.map(|record| [prefix, record]),
            "{row}"
        );
        let printed = match record {
            Some(record) => std::format!("record {record}\n"),
            None => "raw\n".to_string(),
        };
        assert_eq!(answered(includedir, prefix, &recorded), printed, "{row}");
    }
}

/// In `docs/agents/tools.md`, the rules-held-twice row for the prefix rule and the list of
/// `digest-prefixes` cases each name the test that checks [`prefixes`] and the launcher's
/// `digest-prefixes` command against the same rows.
#[test]
fn the_tools_guide_names_the_case_that_gives_the_prefix_rule_s_rows_to_both_holders() {
    // The function reference catches a stale case name at compile time, and `stringify!` gives
    // the guide check the same identifier.
    macro_rules! named {
        ($case:ident) => {{
            let _: fn() = $case;
            stringify!($case)
        }};
    }
    let case =
        named!(the_build_and_the_tool_s_word_give_one_answer_for_each_row_of_the_prefix_rule);
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let guide = std::fs::read_to_string(manifest.join("../../docs/agents/tools.md")).unwrap();
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let behind = " of `crates/spdk-sys/src/select_tests.rs` gives one table of rows to ";
    let named: Vec<&str> = guide
        .match_indices(behind)
        .map(|(at, _)| {
            let ahead = guide[..at].trim_end_matches('`');
            ahead.rsplit('`').next().unwrap()
        })
        .collect();
    assert_eq!(
        named,
        [case, case],
        "the case named by the row of rules held twice and by the list of `digest-prefixes` cases"
    );
}

/// An install gives the digest of its patch set on the one `Patches` line of its build record,
/// `build.txt` in `share/spdk-sys` under the prefix its metadata prints, and the build reads no
/// other place: a record as the controlled build writes it gives the line's digest and none of
/// the digests of its other lines, with its lines ended by line feeds or by carriage returns and
/// line feeds. An install
/// gives no digest where it holds no record; where the record holds no such line, the line
/// twice, a line of another value beside the one of a digest, or the words behind other text of
/// a line or behind a carriage return inside one; where the line's value is no 64 lowercase
/// hexadecimal digits, a digest with a carriage return and more text behind it, one of 65
/// digits and one with the letter `g` among them; where the record holds a byte that is no
/// UTF-8 beside its line; where the record is longer than 1 MiB, the most the build takes of
/// one, which a record of exactly that many bytes shows read; where the record is a FIFO, which
/// is read by no byte: a writer waits
/// there to hand a reader the record's text, which a reader that read the FIFO would give as the
/// digest; where the prefix names
/// another directory, is a relative path to the install or is empty;
/// and where the library directory the archives link from is another than the prefix and `/lib`.
/// A record gives its `Archive: ` lines in its order, each ended by one line feed, and none where
/// it holds none. Its digest is handed on where the lane's measure of the linked archives is the
/// SHA-256 of those lines and where the lane states no measure, and is withheld for another
/// measure, for a measure of no bytes and for a record with no such line under any measure.
/// A measure that is no UTF-8 gives what no measure gives, as Cargo keys the variable.
/// The opener reads the type again of the file it opened: it hands on no opened FIFO, which it
/// does not wait on where the FIFO has no writer, and no opened directory, and it hands on an
/// opened record. Where a keeper holds the FIFO open with the record's text in it, neither the
/// read of the record nor the opener takes a byte of that text.
#[test]
fn an_install_gives_the_digest_of_the_one_patches_line_of_its_build_record_alone() {
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::OpenOptionsExt as _;
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const INPUTS: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let tree = Tree::new("install-patches");
    let prefix = tree.0.to_str().unwrap();
    let (printed, libdir) = (prefix.to_string(), std::format!("{prefix}/lib"));
    let read = |printed: &str, libdir: &str| {
        let file = record_directory(printed, libdir).map(|directory| record_file(&directory));
        let opened = file.and_then(|file| crate::select::regular(Path::new(&file)).ok()?);
        opened.and_then(install_patches)
    };
    let given =
        move |printed: &str, libdir: &str| read(printed, libdir).map(|record| record.patches);
    assert_eq!(
        given(&printed, &libdir),
        None,
        "an install with no build record"
    );
    let record = tree.0.join("share/spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    let written = |patches: &str| {
        std::format!(
            "Source: SPDK a DPDK b\n{patches}Build inputs: {INPUTS}\nCompilers: GCC: (GNU) 11\n\
             Configure: {INPUTS}\nArchive: {INPUTS}  libspdk_nvme.a\n"
        )
    };
    let line = std::format!("Patches: {APPLIED}\n");
    let stated = |text: &str, printed: &str, libdir: &str| {
        std::fs::write(&record, text).unwrap();
        given(printed, libdir)
    };
    let applied = Some(APPLIED.to_string());
    let texts = [written(&line), written(&line).replace('\n', "\r\n")];
    // The record's `Archive: ` lines, each ended by one line feed, in the record's order.
    let archive = std::format!("Archive: {INPUTS}  libspdk_nvme.a\n");
    for text in &texts {
        std::fs::write(&record, text).unwrap();
        let archives = read(&printed, &libdir).map(|record| record.archives);
        assert_eq!(archives.as_deref(), Some(archive.as_str()), "{text:?}");
    }
    let second = std::format!("Archive: {APPLIED}  librte_eal.a\n");
    for (text, archives) in [
        (
            std::format!("{second}{}", texts[0]),
            [second.as_str(), archive.as_str()].concat(),
        ),
        (std::format!("{line} Archive: x\n"), String::new()),
    ] {
        std::fs::write(&record, &text).unwrap();
        let lines = read(&printed, &libdir).map(|record| record.archives);
        assert_eq!(lines, Some(archives), "{text:?}");
    }
    // The lines state an archive's row by its whole name and its whole digest, on a line of its own.
    let lines = [second.as_str(), archive.as_str()].concat();
    for (name, digest, stated) in [
        ("libspdk_nvme.a", INPUTS, true),
        ("librte_eal.a", APPLIED, true),
        ("libspdk_nvme.a", APPLIED, false),
        ("spdk_nvme.a", INPUTS, false),
        ("libspdk_nvme.a", &INPUTS[1..], false),
        ("libspdk_nvme", INPUTS, false),
    ] {
        assert_eq!(states(&lines, name, digest), stated, "{name} {digest}");
    }
    // And they name an archive by its whole file name, whatever digest its line states.
    for (name, named) in [
        ("libspdk_nvme.a", true),
        ("librte_eal.a", true),
        ("spdk_nvme.a", false),
        ("libspdk_nvme", false),
        (INPUTS, false),
    ] {
        assert_eq!(names(&lines, name), named, "{name}");
    }
    // Two lines of one name state no digest for it, neither the first's nor the second's, and the
    // name stands. A line whose name ends in a carriage return is no line of the name without
    // it, and is a line of the name with it.
    let twice = std::format!("Archive: {APPLIED}  libspdk_nvme.a\n{archive}");
    for digest in [APPLIED, INPUTS] {
        assert!(!states(&twice, "libspdk_nvme.a", digest), "{digest}");
    }
    assert!(names(&twice, "libspdk_nvme.a"));
    // A name on two rows is a repeated name, whatever the two rows state and whichever archive
    // it is; two names that differ by a carriage return at the end are two names.
    assert!(repeats(&twice) && !repeats(&lines));
    let unlinked = "Archive: x  libunlinked.a\n";
    assert!(repeats(&[lines.as_str(), unlinked, unlinked].concat()));
    assert!(!repeats(&[lines.as_str(), unlinked].concat()));
    assert!(!repeats(
        &[archive.as_str(), archive.replace('\n', "\r\n").as_str()].concat()
    ));
    let returned = std::format!("Archive: {INPUTS}  libspdk_nvme.a\r\n");
    for (name, held) in [("libspdk_nvme.a", false), ("libspdk_nvme.a\r", true)] {
        assert_eq!(states(&returned, name, INPUTS), held, "{name:?}");
        assert_eq!(names(&returned, name), held, "{name:?}");
    }
    // The digest is handed on where the lane's measure of the linked archives is the SHA-256 of the
    // record's `Archive: ` lines, and with no measure stated. A value that is no UTF-8 is read as
    // Cargo keys it, as no value.
    let handed =
        |archives, measured: Option<&OsStr>| agreed(APPLIED.to_string(), archives, measured);
    let unread = std::os::unix::ffi::OsStrExt::from_bytes(&[0x66, 0xff][..]);
    for archives in [Some(INPUTS), None] {
        assert_eq!(
            handed(archives, Some(unread)),
            handed(archives, None),
            "{archives:?} under a value that is no UTF-8"
        );
    }
    for (archives, measured, agrees) in [
        (Some(INPUTS), Some(INPUTS), true),
        (Some(INPUTS), None, true),
        (None, None, true),
        (Some(INPUTS), Some(APPLIED), false),
        (Some(INPUTS), Some(""), false),
        (None, Some(INPUTS), false),
        (None, Some(""), false),
    ] {
        let row = std::format!("{archives:?} under {measured:?}");
        assert_eq!(
            handed(archives, measured.map(OsStr::new)),
            agrees.then(|| APPLIED.to_string()),
            "{row}"
        );
    }
    for text in &texts {
        assert_eq!(stated(text, &printed, &libdir), applied, "{text:?}");
    }
    let short = std::format!("Patches: {}\n", &APPLIED[1..]);
    let none = [
        written(""),
        written(&std::format!("{line}{line}")),
        written(&std::format!("{short}{line}")),
        written(&std::format!("{line}{short}")),
        written(&std::format!("Old {line}")),
        written(&std::format!(" {line}")),
        written(&std::format!("Compilers: x\r{line}")),
        written(&std::format!("Patches: {APPLIED}\rmore\n")),
        written(&std::format!("Patches: {}\n", APPLIED.to_uppercase())),
        written(&short),
        written(&std::format!("Patches: {APPLIED}0\n")),
        written(&std::format!("Patches: {}g\n", &APPLIED[1..])),
        written(&std::format!("Patches: {APPLIED} \n")),
        written("Patches: unrecorded\n"),
        written("Patches: \n"),
        String::new(),
    ];
    for text in &none {
        assert_eq!(stated(text, &printed, &libdir), None, "{text:?}");
    }
    let held = written(&line);
    // The prefix as a path from the working directory, which names the install's own record.
    let up = "../".repeat(std::env::current_dir().unwrap().components().count());
    let relative = std::format!("{up}{}", &prefix[1..]);
    assert!(
        Path::new(&relative)
            .join("share/spdk-sys/build.txt")
            .is_file()
    );
    for (printed, libdir) in [
        (std::format!("{prefix}/share"), libdir.clone()),
        (relative.clone(), std::format!("{relative}/lib")),
        (printed.clone(), std::format!("{prefix}/lib64")),
        (printed.clone(), std::format!("{prefix}/lib/")),
        (printed.clone(), "/elsewhere/lib".to_string()),
        (printed.clone(), prefix.to_string()),
    ] {
        let row = std::format!("{printed} with {libdir}");
        assert_eq!(stated(&held, &printed, &libdir), None, "{row}");
    }
    assert_eq!(record_directory("", "/lib"), None, "no prefix");
    // A record of the bound's bytes, 1 MiB, is read, and one of a byte more gives no digest: the line
    // stands at the record's head, and a last line of other text fills it to its length.
    const BOUND: usize = 1 << 20;
    let filled = |bytes: usize| {
        let rest = "#".repeat(bytes - held.len() - 1);
        std::format!("{held}{rest}\n")
    };
    let whole = stated(&filled(BOUND), &printed, &libdir);
    assert_eq!(whole, applied, "a record of the bound's bytes");
    let longer = stated(&filled(BOUND + 1), &printed, &libdir);
    assert_eq!(longer, None, "a record of a byte above the bound");
    // A byte that is no UTF-8 behind the record's lines: the record is not read as text.
    let bytes = [held.as_bytes(), b"\xff\n"].concat();
    std::fs::write(&record, bytes).unwrap();
    assert_eq!(given(&printed, &libdir), None, "no UTF-8");
    // A FIFO in the record's place with no writer: an open of it that waits would not return, so
    // each call here runs on a thread of its own under a limit. The type is read again of the file
    // the open gives: a FIFO, which the open does not wait on, and a directory, which opens for
    // reading, are handed on to no reader, and a regular file is.
    std::fs::remove_file(&record).unwrap();
    let made = Command::new("mkfifo").arg(&record).status().unwrap();
    assert!(made.success(), "mkfifo {}", record.display());
    let kept = |path: &Path| {
        let path = path.to_path_buf();
        within(move || opened(&path).map(|file| file.is_some()).ok())
    };
    assert_eq!(kept(&record), Some(false), "a FIFO with no writer");
    // A keeper then holds the FIFO open for reading and writing, and the record's text stands in
    // it: a reader that opened the FIFO would find a writer and read that text. Behind both calls
    // the keeper reads the whole text back, so neither took a byte of it.
    let mut keeper = std::fs::File::options();
    keeper.read(true).write(true).custom_flags(0o4000);
    let mut keeper = keeper.open(&record).unwrap();
    keeper.write_all(held.as_bytes()).unwrap();
    let (stated, at) = (printed.clone(), libdir.clone());
    let taken = within(move || given(&stated, &at));
    assert_eq!(taken, None, "a FIFO that holds the record's text");
    assert_eq!(kept(&record), Some(false), "an opened FIFO");
    let mut unread = std::vec![0; held.len() + 1];
    let stands = keeper.read(&mut unread).ok();
    assert_eq!(stands, Some(held.len()), "the FIFO's text stays unread");
    assert_eq!(&unread[..held.len()], held.as_bytes());
    drop(keeper);
    assert_eq!(kept(&tree.0), Some(false), "an opened directory");
    std::fs::remove_file(&record).unwrap();
    std::fs::write(&record, &held).unwrap();
    assert_eq!(kept(&record), Some(true), "an opened record");
}

/// Runs `call` on a thread of its own and gives its answer. A call that gives none inside 20
/// seconds, as an open that waits at a FIFO with no writer, fails the case that asked, and the
/// thread it waits on ends with the test program.
fn within<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || drop(sender.send(call())));
    let limit = std::time::Duration::from_secs(20);
    let answer = receiver.recv_timeout(limit);
    answer.expect("the call returns inside its limit")
}

/// The build opens the install's record and each of its archives beneath the held directory of
/// the resolved prefix and follows no link on the way. Over a prefix whose record states one patch
/// set, a foreign tree beside it whose name opens with the prefix's and whose record states
/// another, and a third tree under another directory: the record's place is resolved, `share` is
/// then exchanged for a link to the foreign tree's, and the open beneath the held directory gives
/// no file, where an open of the resolved path by its name reads the foreign record. With `share`
/// back the open gives the prefix's record. The record's own name exchanged for a link to the
/// foreign record, for a FIFO and for a directory gives no file, the FIFO without a wait, and
/// with no byte taken of a text that a keeper holds in it; a
/// place that holds `..` or opens at the root gives none. The prefix itself then moves to another
/// name and a link to the foreign tree takes its name: the open beneath the held directory still
/// gives the prefix's record, where an open by name reads the foreign one, the record resolved
/// again by name, which now leads out of the held prefix, is refused, and an entry of `lib` is
/// asked of the held prefix's `lib` and not of the foreign one. With the directory above the
/// prefix exchanged for a link to the third tree's behind the prefix's resolution, the resolved
/// name leads to a directory of another name, and it is not held. An archive of the prefix's own
/// `lib` is opened the same way, and one that a link leads to outside `lib`, one under `lib64`
/// and a file of the prefix outside `lib` are not.
#[test]
fn a_file_is_opened_beneath_the_held_prefix_and_no_link_is_followed_behind_its_resolution() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const FOREIGN: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let tree = Tree::new("held-prefix");
    let (outer, other) = (tree.0.join("outer"), tree.0.join("other"));
    let (prefix, foreign) = (outer.join("prefix"), outer.join("prefix-foreign"));
    for (root, patches) in [
        (&prefix, APPLIED),
        (&foreign, FOREIGN),
        (&other.join("prefix"), FOREIGN),
    ] {
        std::fs::create_dir_all(root.join("share/spdk-sys")).unwrap();
        let record = root.join("share/spdk-sys/build.txt");
        std::fs::write(record, std::format!("Patches: {patches}\n")).unwrap();
        std::fs::create_dir(root.join("lib")).unwrap();
        std::fs::write(root.join("lib/libown.a"), patches).unwrap();
    }
    std::fs::write(foreign.join("lib/libforeign.a"), FOREIGN).unwrap();
    let held = Held::open(&prefix).unwrap();
    let stated = |opened: Option<std::fs::File>| {
        let record = opened.and_then(install_patches);
        record.map(|record| record.patches)
    };
    let named = |path: &Path| stated(crate::select::regular(path).unwrap());
    assert_eq!(stated(held.record()).as_deref(), Some(APPLIED));
    let record = prefix.join("share/spdk-sys/build.txt");
    let below = held.record_below().unwrap();
    assert_eq!(below, Path::new("share/spdk-sys/build.txt"));
    let (share, kept) = (prefix.join("share"), prefix.join("share-kept"));
    std::fs::rename(&share, &kept).unwrap();
    std::os::unix::fs::symlink(foreign.join("share"), &share).unwrap();
    assert_eq!(named(&record).as_deref(), Some(FOREIGN));
    assert_eq!(stated(held.beneath(&below)), None, "a link at `share`");
    std::fs::remove_file(&share).unwrap();
    std::fs::rename(&kept, &share).unwrap();
    assert_eq!(stated(held.beneath(&below)).as_deref(), Some(APPLIED));
    // The record's own name, exchanged behind the resolution for a link, a FIFO and a directory.
    let kept = record.with_file_name("kept.txt");
    std::fs::rename(&record, &kept).unwrap();
    std::os::unix::fs::symlink(foreign.join("share/spdk-sys/build.txt"), &record).unwrap();
    assert_eq!(named(&record).as_deref(), Some(FOREIGN));
    assert_eq!(stated(held.beneath(&below)), None, "a link at the name");
    std::fs::remove_file(&record).unwrap();
    let made = Command::new("mkfifo").arg(&record).status().unwrap();
    assert!(made.success(), "mkfifo {}", record.display());
    let (root, place) = (prefix.clone(), below.clone());
    let opened =
        within(move || Held::open(&root).is_some_and(|held| held.beneath(&place).is_some()));
    assert!(!opened, "a FIFO at the name");
    // A keeper then holds the FIFO open for reading and writing with a record's text in it: the
    // open beneath the held directory finds a writer and bytes to read, refuses the FIFO by its
    // type and takes no byte, so the keeper reads the whole text back.
    let payload = std::format!("Patches: {FOREIGN}\n");
    let mut keeper = std::fs::File::options();
    keeper.read(true).write(true);
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut keeper, 0o4000);
    let mut keeper = keeper.open(&record).unwrap();
    std::io::Write::write_all(&mut keeper, payload.as_bytes()).unwrap();
    let (root, place) = (prefix.clone(), below.clone());
    let opened =
        within(move || Held::open(&root).is_some_and(|held| held.beneath(&place).is_some()));
    assert!(!opened, "a FIFO that holds a record's text");
    let mut unread = std::vec![0; payload.len() + 1];
    let stands = std::io::Read::read(&mut keeper, &mut unread).ok();
    assert_eq!(stands, Some(payload.len()), "the FIFO's text stays unread");
    assert_eq!(&unread[..payload.len()], payload.as_bytes());
    drop(keeper);
    std::fs::remove_file(&record).unwrap();
    std::fs::create_dir(&record).unwrap();
    assert!(held.beneath(&below).is_none(), "a directory at the name");
    std::fs::remove_dir(&record).unwrap();
    std::fs::rename(&kept, &record).unwrap();
    let climbing = Path::new("../prefix-foreign/share/spdk-sys/build.txt");
    assert!(prefix.join(climbing).is_file());
    assert!(held.beneath(climbing).is_none(), "a place that climbs");
    let inside = Path::new("share/../share/spdk-sys/build.txt");
    assert!(prefix.join(inside).is_file());
    assert!(
        held.beneath(inside).is_none(),
        "a place with `..` inside it"
    );
    assert!(held.beneath(&record).is_none(), "a place at the root");
    let moved = outer.join("moved");
    std::fs::rename(&prefix, &moved).unwrap();
    std::os::unix::fs::symlink(&foreign, &prefix).unwrap();
    assert_eq!(named(&record).as_deref(), Some(FOREIGN));
    assert_eq!(stated(held.beneath(&below)).as_deref(), Some(APPLIED));
    assert_eq!(stated(held.record()), None, "a prefix that leads elsewhere");
    assert!(prefix.join("lib/libforeign.a").is_file());
    let stands = ["libown.a", "libforeign.a"].map(|name| held.stands(name));
    assert_eq!(stands, [Some(true), Some(false)], "the held `lib`");
    std::fs::remove_file(&prefix).unwrap();
    std::fs::rename(&moved, &prefix).unwrap();
    // The directory above the prefix, exchanged behind the prefix's resolution.
    let (resolved, kept) = (std::fs::canonicalize(&prefix).unwrap(), tree.0.join("kept"));
    std::fs::rename(&outer, &kept).unwrap();
    std::os::unix::fs::symlink(&other, &outer).unwrap();
    assert_eq!(named(&record).as_deref(), Some(FOREIGN));
    assert!(Held::at(resolved.clone()).is_none(), "a directory above");
    std::fs::remove_file(&outer).unwrap();
    std::fs::rename(&kept, &outer).unwrap();
    assert!(Held::at(resolved).is_some(), "the prefix's own directory");
    let read = |opened: Option<std::fs::File>| opened.map(std::io::read_to_string);
    let own = read(held.archive(&prefix.join("lib/libown.a")));
    assert_eq!(own.map(Result::unwrap).as_deref(), Some(APPLIED));
    let led = prefix.join("lib/libled.a");
    std::os::unix::fs::symlink(foreign.join("lib/libown.a"), &led).unwrap();
    assert!(held.archive(&led).is_none(), "an archive outside `lib`");
    std::fs::create_dir(prefix.join("lib64")).unwrap();
    std::fs::write(prefix.join("lib64/libown.a"), APPLIED).unwrap();
    let beside = held.archive(&prefix.join("lib64/libown.a"));
    assert!(beside.is_none(), "an archive under `lib64`");
    let record = prefix.join("lib/librecord.a");
    std::os::unix::fs::symlink(prefix.join("share/spdk-sys/build.txt"), &record).unwrap();
    assert!(
        held.archive(&record).is_none(),
        "a file of the prefix outside `lib`"
    );
}

/// The build makes each copy of an archive exclusively and under the archive's permission bits
/// with the owner's read bit. A file created like one of mode 0600 has mode 0600; like one of
/// mode 0664, which the mask of the test process may narrow at the creation, 0664; like one of
/// mode 0040, whose owner reads it through no bit of its own, 0440. A second file at a name that
/// stands is refused as one that already exists, and the standing file keeps its bytes.
#[test]
fn a_copy_is_created_once_under_its_archive_s_bits_and_its_owner_s_read_bit() {
    let tree = Tree::new("created-copy");
    let like = tree.0.join("like");
    std::fs::write(&like, "").unwrap();
    for (bits, given) in [(0o600, 0o600), (0o664, 0o664), (0o040, 0o440)] {
        set_mode(&like, bits);
        let archive = std::fs::metadata(&like).unwrap();
        let copy = tree.0.join(std::format!("copy-{bits:o}"));
        let mut made = created(&copy, &archive).unwrap();
        assert_eq!(mode_of(&copy), given, "like a file of mode {bits:o}");
        std::io::Write::write_all(&mut made, b"copied").unwrap();
        let again = created(&copy, &archive).map_err(|error| error.kind());
        assert_eq!(again.err(), Some(std::io::ErrorKind::AlreadyExists));
        assert_eq!(std::fs::read(&copy).unwrap(), b"copied");
    }
}

/// Starts a writer that waits to hand `text` to the first reader that opens the FIFO `fifo`: its
/// open returns once the FIFO is open for reading, so a reader that opens the FIFO reads `text`
/// to its end and shows it in what it gives, where it would otherwise wait with no end. The
/// write's outcome is dropped: it fails where the FIFO's reader is gone again, as one that opened
/// the FIFO to read its type and no byte.
fn offered(fifo: &Path, text: &str) -> std::thread::JoinHandle<()> {
    let (fifo, text) = (fifo.to_path_buf(), text.to_string());
    std::thread::spawn(move || drop(std::fs::write(fifo, text)))
}

/// Ends the writer that [`offered`] started for `fifo`, whether a reader opened the FIFO or none
/// did: an open for reading and writing does not wait, and lets the writer's open return.
fn withdrawn(fifo: &Path, writer: std::thread::JoinHandle<()>) {
    let opened = std::fs::File::options().read(true).write(true).open(fifo);
    let opened = opened.unwrap_or_else(|error| std::panic!("{}: {error}", fifo.display()));
    writer.join().expect("the writer ends");
    drop(opened);
}

/// The build script hands the library the digest of the build record of the install the build
/// links, and no other digest, and only where the record describes the archives the lane
/// measured. Each build states `SPDK_SYS_ARCHIVES`, as the lane does: the SHA-256 of the
/// `Archive: ` lines it measured, here by `sha256sum` over the lines a record holds. Over a copy
/// of the host's install, the build script's lines, as Cargo keeps them beside its output
/// directory, hold `SPDK_SYS_INSTALL_PATCHES` with no value while the copy holds no record, also
/// once `share` stands with no record directory in it and a changed variable reruns the script.
/// The record's directory and a record, created then with no other input changed, rerun the
/// script, and the lines hold the record's digest, which is no patch set of this tree. The lines
/// hold no value again once the record's directory stands empty and a changed variable reruns
/// the script. A record written into that directory then reruns the script with no other input
/// changed, and the lines hold the record's digest. The library of that build holds the record's
/// digest as `INSTALL_PATCHES`: the case of the constant passes inside it, where the install's
/// digest and the commit's differ, and the nested run is held to that case's own passing line,
/// since its status alone passes a filter that names no case. The record replaced by one of
/// another digest reruns the script the same way, and so does a record written again in its
/// place under a directory that its user may search and not list, where Cargo reads the
/// directory's own time alone. The record removed leaves the lines with no value. They hold no
/// value either for a record whose `Archive: ` lines are other than the measured ones, for one
/// that holds no such line, and for the copy's `lib` made a link to a second directory whose
/// lines the variable states, the record under the prefix stating the prefix's own; under that
/// link they hold no value with the variable unset either, since the linked archives are not
/// the prefix's own; nor do they where one linked archive of the copy's own `lib` is a link to
/// a file outside the prefix, under a record whose lines the variable states, nor where a
/// library that the link takes by a bare name has an entry of its archive's name in that `lib`
/// which leads nowhere, with the variable unset. With the variable unset they hold the copy's
/// digest where the record's directory is a link to the copy's own under another name in its
/// `share`, and where the record's last name is a link to the copy's record under another name
/// beside it; they hold no value, and the build links, where the record's directory is a link to
/// one outside the prefix, whose record states another patch set than the copy's own, and where
/// the record's last name is a link to that record. With the
/// archives moved under another name than `lib` and the metadata's library directory renamed
/// with them, the record under the unchanged prefix, which states the measured lines, gives no
/// value: it is no record of the linked archives. A build script that handed the commit's digest
/// in either place, read the record under the install's library directory or its include root,
/// read it whatever library directory the archives link from or whatever archives the lane
/// measured, read it by its name through a link that leads out of the prefix, resolved its
/// directory alone, or refused a link that stays under the prefix, kept no digest or named no
/// rerun input for the record, for the record's own file or
/// for an install whose `share` holds no record directory yet, and a library that read one of
/// the two digests as the other, fail here.
#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_hands_the_library_the_patch_set_of_the_linked_install_s_build_record() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const REPLACED: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    const CONSTANT: &str =
        "select_tests::the_library_s_install_patches_is_the_digest_the_build_handed_it_or_none";
    assert_ne!(APPLIED, crate::COMMIT_PATCHES);
    let warm = Warm::new("install-patches-built");
    let handed = |digest: Option<&str>, stated: &str| {
        let built = warm.cargo(&["build"], digest, None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let lines = built.script.unwrap().out.with_file_name("output");
        let lines = std::fs::read_to_string(lines).unwrap();
        let line = std::format!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={stated}");
        assert!(
            lines.lines().any(|held| held == line),
            "{digest:?}: {lines}"
        );
        lines
    };
    // A record of `patches` with the `Archive: ` lines `archives`, and the value the lane states in
    // `SPDK_SYS_ARCHIVES` for an install it measured those lines of: their SHA-256, by `sha256sum`.
    // The first lines are the rows of the copy's own archives, to which the build holds each copy
    // it stages, and the second those rows and the row of one archive more,
    // which the link does not take.
    let written = |patches: &str, archives: &str| {
        std::format!("Source: SPDK a DPDK b\nPatches: {patches}\n{archives}")
    };
    let measure = |archives: &str| {
        let file = warm.tree.0.join("archive-lines");
        std::fs::write(&file, archives).unwrap();
        sha256(&file)
    };
    let first = archive_rows(&warm.lib);
    let second = std::format!("{first}Archive: {REPLACED}  libkestrike_unlinked.a\n");
    let (measured, other) = (measure(&first), measure(&second));
    let (measured, other) = (Some(measured.as_str()), Some(other.as_str()));
    handed(Some("no-directory"), "");
    // `share` stands with no record directory in it at the script's run: the directory and a record are
    // then created with no other input changed.
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    let directory = record.parent().unwrap();
    std::fs::create_dir(directory.parent().unwrap()).unwrap();
    handed(measured, "");
    std::fs::create_dir(directory).unwrap();
    std::fs::write(&record, written(APPLIED, &first)).unwrap();
    handed(measured, APPLIED);
    std::fs::remove_file(&record).unwrap();
    handed(other, "");
    std::fs::write(&record, written(APPLIED, &second)).unwrap();
    handed(other, APPLIED);
    let constant = warm.cargo(&["test", CONSTANT, "--lib"], other, None);
    // The status alone would pass a run whose filter names no case.
    let passing = std::format!("test {CONSTANT} ... ok");
    assert!(
        constant.passed && constant.stdout.lines().any(|line| line == passing),
        "{CONSTANT}:\n{}\n{}",
        constant.stdout,
        constant.stderr
    );
    std::fs::write(&record, written(REPLACED, &second)).unwrap();
    handed(other, REPLACED);
    // The build's user may search the record's directory and not list it: Cargo then reads the
    // directory's own time alone, and the record, written again in its place, is its own rerun input,
    // which the script's lines name. A user who may list any directory reads the record's time by
    // the directory's line as well, so the lines are held beside the digest. The mode is put back
    // ahead of a failure's report, so a failed run leaves a directory that its owner can remove.
    set_mode(directory, 0o111);
    std::fs::write(&record, written(APPLIED, &second)).unwrap();
    let searched = std::panic::AssertUnwindSafe(|| handed(other, APPLIED));
    let searched = std::panic::catch_unwind(searched);
    set_mode(directory, 0o700);
    let lines = searched.unwrap_or_else(|failed| std::panic::resume_unwind(failed));
    let named = std::format!("cargo::rerun-if-changed={}", record.display());
    assert!(lines.lines().any(|line| line == named), "{lines}");
    std::fs::remove_file(&record).unwrap();
    handed(other, "");
    // A record whose `Archive: ` lines are not the ones the lane measured, and one that holds none:
    // neither describes the linked archives.
    std::fs::write(&record, written(APPLIED, &first)).unwrap();
    handed(other, "");
    std::fs::write(&record, written(APPLIED, "")).unwrap();
    handed(other, "");
    // The prefix's `lib` a link to a second directory, whose archives the lane measured: the record
    // under the prefix states the lines of the prefix's own build.
    std::fs::write(&record, written(APPLIED, &first)).unwrap();
    let linked = warm.tree.0.join("second");
    std::fs::rename(&warm.lib, &linked).unwrap();
    std::os::unix::fs::symlink(&linked, &warm.lib).unwrap();
    handed(other, "");
    // The lane states no measure, and the record is bound by its place: the linked archives are not
    // the prefix's own.
    handed(None, "");
    std::fs::remove_file(&warm.lib).unwrap();
    std::fs::rename(&linked, &warm.lib).unwrap();
    // One linked archive of the prefix's own `lib` a link to a file outside the prefix, under the
    // variable of the lines the record states: that archive is not the prefix's own.
    let archive = warm.lib.join("libspdk_nvme.a");
    let outside = warm.tree.0.join("libspdk_nvme.a");
    std::fs::rename(&archive, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &archive).unwrap();
    handed(measured, "");
    std::fs::remove_file(&archive).unwrap();
    std::fs::rename(&outside, &archive).unwrap();
    // A library the link takes by a bare name, which the case names in the copied metadata here so
    // that the copy holds no archive of it, has an entry of its archive's name in the prefix's own
    // `lib`, a link that leads nowhere, and the lane states no measure: that entry is not the
    // prefix's own. No state behind this one links.
    warm.links("-lkestrike_nowhere_row");
    let bare = warm.lib.join("libkestrike_nowhere_row.a");
    std::os::unix::fs::symlink(warm.tree.0.join("absent"), &bare).unwrap();
    handed(None, "");
    std::fs::remove_file(&bare).unwrap();
    // The record's directory a link to the copy's own under another name in its `share`, where the
    // record is written again, which reruns the script, and the lane states no measure: a link that
    // stays under the prefix gives the copy's digest.
    let (kept, outside) = (directory.with_file_name("kept"), warm.tree.0.join("record"));
    std::fs::rename(directory, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, directory).unwrap();
    std::fs::write(&record, written(APPLIED, &first)).unwrap();
    handed(None, APPLIED);
    // The record's directory a link to one outside the copy, whose record states another patch set:
    // the record that the name leads to is not the prefix's own, and the build links and hands on no
    // digest.
    let foreign = outside.join("build.txt");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(&foreign, written(REPLACED, &first)).unwrap();
    std::fs::remove_file(directory).unwrap();
    std::os::unix::fs::symlink(&outside, directory).unwrap();
    handed(None, "");
    // The record's directory the copy's own again and the record's last name a link: to the copy's
    // record under another name beside it, which gives the copy's digest, and then to the record
    // outside the copy, which gives none. Each exchange moves the directory's time, which reruns the
    // script.
    std::fs::remove_file(directory).unwrap();
    std::fs::rename(&kept, directory).unwrap();
    let beside = record.with_file_name("kept.txt");
    std::fs::rename(&record, &beside).unwrap();
    for (target, stated) in [(&beside, APPLIED), (&foreign, "")] {
        std::os::unix::fs::symlink(target, &record).unwrap();
        handed(None, stated);
        std::fs::remove_file(&record).unwrap();
    }
    std::fs::rename(&beside, &record).unwrap();
    // The archives under another name than `lib`, the metadata's library directory renamed with them and
    // the prefix as it was: the record stands under the prefix, states the lines the lane measured and
    // is no record of the linked archives.
    std::fs::write(&record, written(APPLIED, &second)).unwrap();
    let copy = warm.lib.parent().unwrap().to_str().unwrap();
    std::fs::rename(&warm.lib, warm.lib.with_file_name("archives")).unwrap();
    for entry in std::fs::read_dir(&warm.modules).unwrap() {
        let file = entry.unwrap().path();
        let text = std::fs::read_to_string(&file).unwrap();
        let text = text.replace("prefix}/lib\n", "prefix}/archives\n").replace(
            &std::format!("{copy}/lib "),
            &std::format!("{copy}/archives "),
        );
        std::fs::write(&file, text).unwrap();
    }
    handed(other, "");
}

/// The library's `INSTALL_PATCHES` is what the build script handed this build: the digest, or
/// `None` for the value of no bytes that an install without a digest gives. Its `COMMIT_PATCHES`
/// is the commit's digest as the script handed it, so a library that read one of the two
/// variables for the other fails in a build whose two digests differ.
#[test]
fn the_library_s_install_patches_is_the_digest_the_build_handed_it_or_none() {
    let handed = env!("SPDK_SYS_INSTALL_PATCHES");
    let digest = (!handed.is_empty()).then_some(handed);
    assert_eq!(crate::INSTALL_PATCHES, digest);
    assert_eq!(crate::COMMIT_PATCHES, env!("SPDK_SYS_COMMIT_PATCHES"));
}

/// The test substitutes ENA and EAL archives in a copy of the host installation. A release
/// build fails for each of the five marked patches whose symbol the archives leave undefined.
/// The error names that patch file alone, and the build stops before writing the shim,
/// published copies, or link plan. A debug build of the same install passes and reports the
/// same line once as a warning. Both profiles pass when the archives define the five symbols,
/// also with a further mark in the driver.
#[cfg(not(spdk_sys_asan))]
#[test]
fn a_release_build_stops_on_an_install_without_a_marked_patch_and_a_debug_build_warns_once() {
    const MARKS: [(&str, &str); 3] = [
        (
            "0008-ena-return-failed-statistics-command.patch",
            "ena_xstats_return_failed_command",
        ),
        (
            "0009-ena-reset-before-freeing-admin-queues.patch",
            "ena_probe_reset_before_free",
        ),
        (
            "0010-ena-keep-queues-of-a-failed-start.patch",
            "ena_start_and_stop_keep_held_queues",
        ),
    ];
    const HOLD: (&str, &str) = (
        "0011-eal-hold-each-page-ahead-of-its-frame-read.patch",
        "eal_memalloc_set_page_hold",
    );
    const LOOKUPS: (&str, &str) = (
        "0013-config-find-no-optional-library-of-the-build-host.patch",
        "eal_config_finds_no_optional_library",
    );
    let warm = Warm::new("lacking");
    let prefix = warm.lib.parent().unwrap().to_str().unwrap().to_string();
    let (driver, eal) = (
        warm.lib.join("librte_net_ena.a"),
        warm.lib.join("librte_eal.a"),
    );
    let install = |without: &str, more: &str| {
        let mut marks = String::from(more);
        for (_, mark) in MARKS.iter().filter(|(_, mark)| *mark != without) {
            marks.push_str(&std::format!("const char {mark}[] = \"1\";\n"));
        }
        ena_archive(&warm.tree.0, &driver, true, true, &marks);
        std::fs::remove_file(&eal).unwrap();
        let held = if without == HOLD.1 {
            "kestrike_eal_without_the_setter"
        } else {
            HOLD.1
        };
        archive_of(&warm.tree.0, &eal, held, "rcs");
        if without != LOOKUPS.1 {
            archive_of(&warm.tree.0, &eal, LOOKUPS.1, "rcs");
        }
    };
    let release = || warm.cargo(&["build", "--release"], None::<&str>, None);
    let debug = || warm.cargo(&["build"], None::<&str>, None);
    let lines = |ran: &Ran, line: &str| ran.stderr.lines().filter(|l| l.contains(line)).count();
    let written = || {
        let mut written = Vec::new();
        for entry in std::fs::read_dir(warm.target.join("release/build")).unwrap() {
            let out = entry.unwrap().path().join("out");
            for name in ["link-plan.txt", "archives", "libspdk_sys_shim.a"] {
                written.extend(out.join(name).exists().then(|| out.join(name)));
            }
        }
        written
    };
    for (patch, symbol) in MARKS.into_iter().chain([HOLD, LOOKUPS]) {
        install(symbol, "");
        let line = std::format!("the install under {prefix} lacks {patch} of ");
        let stopped = release();
        assert!(!stopped.passed, "without {patch}:\n{}", stopped.stderr);
        assert_eq!(lines(&stopped, &line), 1, "{patch}:\n{}", stopped.stderr);
        assert_eq!(written(), Vec::<PathBuf>::new(), "without {patch}");
        let warned = debug();
        assert!(warned.passed, "without {patch}:\n{}", warned.stderr);
        let warning = std::format!("warning: spdk-sys@0.1.0: {line}");
        assert_eq!(lines(&warned, &warning), 1, "{patch}:\n{}", warned.stderr);
    }
    let later = "const char ena_mark_of_a_later_patch[] = \"1\";\n";
    for (more, named) in [("", "every patch"), (later, "one patch more")] {
        install("", more);
        for ran in [release(), debug()] {
            assert!(ran.passed, "{named}:\n{}", ran.stderr);
            assert!(ran.script.is_some(), "{named}:\n{}", ran.stdout);
            assert_eq!(lines(&ran, " lacks "), 0, "{named}:\n{}", ran.stderr);
        }
        assert_eq!(written().len(), 3, "{named}");
    }
}

/// The library's `ENA_STATISTICS_MARK` and `ENA_PROBE_MARK` are each the mark's name as the
/// build script handed it, which is the name the script reads the driver's archive for, and
/// `ENA_STATISTICS_MARKED` and `ENA_PROBE_MARKED` are each whether the script handed that name
/// a second time, as it does for a linked driver archive that defines it. A library that read
/// one of a mark's two variables for the other, or one mark's variables for the other mark's,
/// fails in a build over an archive that defines one mark alone.
#[test]
fn the_library_s_ena_marks_are_the_ones_the_build_handed_it() {
    for (mark, name, marked, in_build, handed) in [
        (
            crate::ENA_STATISTICS_MARK,
            env!("SPDK_SYS_ENA_STATISTICS_MARK"),
            crate::ENA_STATISTICS_MARKED,
            crate::metadata::ENA_STATISTICS_MARK,
            env!("SPDK_SYS_ENA_STATISTICS_MARKED"),
        ),
        (
            crate::ENA_PROBE_MARK,
            env!("SPDK_SYS_ENA_PROBE_MARK"),
            crate::ENA_PROBE_MARKED,
            crate::metadata::ENA_PROBE_MARK,
            env!("SPDK_SYS_ENA_PROBE_MARKED"),
        ),
        (
            crate::ENA_START_MARK,
            env!("SPDK_SYS_ENA_START_MARK"),
            crate::ENA_START_MARKED,
            crate::metadata::ENA_START_MARK,
            env!("SPDK_SYS_ENA_START_MARKED"),
        ),
    ] {
        assert_eq!(mark, in_build);
        assert_eq!(mark, name);
        assert!(handed.is_empty() || handed == mark, "{handed}");
        assert_eq!(marked, !handed.is_empty(), "{mark}");
    }
    assert_eq!(
        crate::ENA_PROBE_MARKED,
        cfg!(spdk_sys_ena_probe_marked),
        "the probe's mark and the configuration the build set for it"
    );
    assert_eq!(
        crate::ENA_START_MARKED,
        cfg!(spdk_sys_ena_start_marked),
        "the start's mark and the configuration the build set for it"
    );
}

/// The build reads the linked ENA driver's archive for the marks of the patch set, of its
/// statistics reads and of its failed probe, and hands the library what it found of each. Over
/// a copy of the host's install the build passes and its
/// script's lines hold each mark's name once and each mark's second variable once, whatever the
/// host's driver holds. With the copy's driver archive replaced by a stand-in whose object holds
/// the two queue release functions with their null test, which the build's check of the second
/// patch asks of every driver, and defines the statistics mark alone, under a changed measure of
/// the archives, the build passes, that mark's second variable holds its name and the probe's
/// holds no bytes. With a stand-in whose object defines both, each second variable holds its
/// name. With one whose object defines neither, a stand-in for a driver that defines no mark,
/// the build passes all the
/// same, each second variable holds no bytes, and the library of that build holds
/// `ENA_STATISTICS_MARKED` and `ENA_PROBE_MARKED` as false: the case of the four constants
/// passes inside it, and the nested run is held to that case's own passing line. The script
/// sets `cfg(spdk_sys_ena_probe_marked)` in the builds whose archive defines the probe's mark
/// and in no other. A build script that refused the archive without a mark, handed a mark for
/// every archive or for none, handed one mark's finding for the other's, or read the archive
/// for another name than the patch's, and a library that read a name's variable for the fact's,
/// fail here.
#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_hands_the_library_whether_the_linked_ena_driver_defines_each_mark() {
    const STATISTICS: &str = "ena_xstats_return_failed_command";
    const PROBE: &str = "ena_probe_reset_before_free";
    const START: &str = "ena_start_and_stop_keep_held_queues";
    const CONFIGURED: [&str; 2] = [
        "cargo::rustc-cfg=spdk_sys_ena_probe_marked",
        "cargo::rustc-cfg=spdk_sys_ena_start_marked",
    ];
    const CONSTANT: &str = "select_tests::the_library_s_ena_marks_are_the_ones_the_build_handed_it";
    let warm = Warm::new("ena-marks");
    let driver = std::format!("lib{}.a", crate::metadata::ENA_ARCHIVE);
    let driver = warm.lib.join(driver);
    // What the script handed for each mark's fact, the statistics mark's first, behind a build
    // that passed, named each mark once and set the configuration with the probe's fact.
    let handed = |measure: &str| {
        let built = warm.cargo(&["build"], measure, None);
        assert!(built.passed, "{measure} builds:\n{}", built.stderr);
        let lines = built.script.unwrap().out.with_file_name("output");
        let lines = std::fs::read_to_string(lines).unwrap();
        let marks = [
            ("STATISTICS", STATISTICS),
            ("PROBE", PROBE),
            ("START", START),
        ];
        let facts = marks.map(|(variable, mark)| {
            let name = std::format!("cargo::rustc-env=SPDK_SYS_ENA_{variable}_MARK={mark}");
            let named = lines.lines().filter(|line| **line == name).count();
            assert_eq!(named, 1, "{measure}: {lines}");
            let marked = std::format!("cargo::rustc-env=SPDK_SYS_ENA_{variable}_MARKED=");
            let mut facts = lines.lines().filter_map(|line| line.strip_prefix(&marked));
            let fact = facts.next().map(ToString::to_string);
            assert_eq!(facts.next(), None, "{measure}: {lines}");
            fact.unwrap_or_else(|| std::panic!("{measure} hands no fact of {mark}: {lines}"))
        });
        for (configuration, fact) in CONFIGURED.iter().zip(&facts[1..]) {
            let configured = lines.lines().filter(|line| line == configuration).count();
            assert_eq!(
                configured,
                usize::from(!fact.is_empty()),
                "{measure}: {lines}"
            );
        }
        facts
    };
    let [statistics, probe, start] = handed("the install's own driver");
    assert!(
        statistics.is_empty() || statistics == STATISTICS,
        "{statistics}"
    );
    assert!(probe.is_empty() || probe == PROBE, "{probe}");
    assert!(start.is_empty() || start == START, "{start}");
    let definition = |mark: &str| std::format!("const char {mark}[] = \"1\";\n");
    ena_archive(&warm.tree.0, &driver, true, true, &definition(STATISTICS));
    assert_eq!(
        handed("a driver that defines the statistics mark alone"),
        [STATISTICS, "", ""]
    );
    let both = std::format!("{}{}", definition(STATISTICS), definition(PROBE));
    ena_archive(&warm.tree.0, &driver, true, true, &both);
    assert_eq!(
        handed("a driver that defines the statistics mark and the probe's"),
        [STATISTICS, PROBE, ""]
    );
    let all = std::format!("{both}{}", definition(START));
    ena_archive(&warm.tree.0, &driver, true, true, &all);
    assert_eq!(
        handed("a driver that defines the three marks"),
        [STATISTICS, PROBE, START]
    );
    ena_archive(&warm.tree.0, &driver, true, true, "");
    let earlier = "a driver of an earlier patch set";
    assert_eq!(handed(earlier), ["", "", ""]);
    let constant = warm.cargo(&["test", CONSTANT, "--lib"], earlier, None);
    // The status alone would pass a run whose filter names no case.
    let passing = std::format!("test {CONSTANT} ... ok");
    assert!(
        constant.passed && constant.stdout.lines().any(|line| line == passing),
        "{CONSTANT}:\n{}\n{}",
        constant.stdout,
        constant.stderr
    );
}

/// The digest of the commit's patch set has two holders: the build script, which takes it of
/// `native/patches` and hands it to the library as `COMMIT_PATCHES`, and the word `patches` of
/// the tool `native-install`, by which `native/install.sh build` writes an install's `Patches`
/// line. The word, started through the checkout's launcher for the crate's `native` directory
/// as the script starts it, prints the library's digest and a line feed, so a change of one
/// holder's rule that gives the tree's patches another digest fails here.
#[test]
fn the_build_and_the_tool_s_word_give_one_digest_for_the_commit_s_patch_set() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (launcher, native) = (
        manifest.join("../../scripts/tool.sh"),
        manifest.join("native"),
    );
    let words = [
        launcher.as_os_str(),
        OsStr::new("native-install"),
        OsStr::new("patches"),
        native.as_os_str(),
    ];
    assert_eq!(
        printed(manifest, &words, None),
        std::format!("{}\n", crate::COMMIT_PATCHES)
    );
}

/// The build takes the commit's patch set by the rule of the word `patches` of the tool
/// `native-install` on every name. Over one scratch crate directory, the compiled build script,
/// run as a bindings-only build, and the word, started through the checkout's launcher, each
/// refuse a tree with no `native/patches`. Both give the SHA-256 of no byte for a directory that
/// holds no patch. Both give one digest for patches made out of the byte
/// order of their names beside a name behind a dot, names of other suffixes, one of them no
/// UTF-8, a name with a backslash and a name with a line feed. Both refuse that tree once it
/// holds a selected name that is no UTF-8 or holds a carriage return, and a FIFO or a directory
/// under a selected name: a writer waits at the FIFO to hand a reader bytes, which a build or a
/// word that read it would take for a patch. A refused build ends at status 1 with the path and
/// the cause on standard error and hands cargo no digest. Every run of the build names
/// `native/patches` to cargo as a rerun input of its own beside `native`. A build that dropped
/// the sort or
/// either filter, wrote a name unescaped, passed over a name the word refuses, read an entry
/// that is no regular file, or refused a directory with no patch in it, fails here.
#[test]
fn the_build_takes_the_commit_s_patch_set_by_the_tool_s_rule_on_every_name() {
    use std::os::unix::ffi::OsStrExt;
    const LINE: &str = "cargo::rustc-env=SPDK_SYS_COMMIT_PATCHES=";
    let tree = Tree::new("commit-patches-rule");
    let native = tree.0.join("native");
    let patches = native.join("patches");
    std::fs::create_dir(&native).unwrap();
    let script = build_script();
    let built = || {
        let run = bindings_only_run(&script, NATIVE, &tree.0);
        let lines = String::from_utf8(run.stdout).unwrap();
        let named = |path: &str| {
            let line = std::format!("cargo::rerun-if-changed={path}");
            lines.lines().filter(|held| **held == line).count()
        };
        assert_eq!(
            (named("native"), named("native/patches")),
            (1, 1),
            "{lines}"
        );
        let digest = lines.lines().find_map(|line| line.strip_prefix(LINE));
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        (run.status.code(), digest.map(String::from), stderr)
    };
    // The word's status and what it printed, started as `native/install.sh` starts it.
    let word = || {
        let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
        let run = Command::new("bash")
            .arg(launcher)
            .args(["native-install", "patches"])
            .arg(&native)
            .env_remove("BASH_ENV")
            .output()
            .unwrap();
        (run.status.code(), String::from_utf8(run.stdout).unwrap())
    };
    let refused = |entry: &Path, cause: &str| {
        let (status, digest, stderr) = built();
        assert_eq!((status, digest), (Some(1), None), "{stderr}");
        let sentence = std::format!(": reading {}: {cause}\n", entry.display());
        assert!(
            stderr.ends_with(&sentence),
            "{stderr:?} ends with {sentence:?}"
        );
        assert_eq!(word(), (Some(1), String::new()), "{}", entry.display());
    };
    refused(
        Path::new("native/patches"),
        "No such file or directory (os error 2)",
    );
    std::fs::create_dir(&patches).unwrap();
    // No patch: one line for each entry is no line, and both give the SHA-256 of no byte.
    const NO_BYTE: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let (status, digest, stderr) = built();
    assert_eq!(
        (status, digest.as_deref()),
        (Some(0), Some(NO_BYTE)),
        "{stderr}"
    );
    assert_eq!(word(), (Some(0), std::format!("{NO_BYTE}\n")));
    let names: [&[u8]; 9] = [
        b"m.patch",
        b"a.patch",
        b"z.patch",
        b"b\\c.patch",
        b"d\ne.patch",
        b"B.patch",
        b".hidden.patch",
        b"notes.txt",
        b"\xff.patch.orig",
    ];
    for name in names {
        std::fs::write(patches.join(OsStr::from_bytes(name)), name).unwrap();
    }
    let (status, digest, stderr) = built();
    assert_eq!(status, Some(0), "{stderr}");
    let digest = digest.expect("a build hands cargo the digest");
    assert_eq!(word(), (Some(0), std::format!("{digest}\n")));
    let run = bindings_only_run(&script, NATIVE, &tree.0);
    let lines = String::from_utf8(run.stdout).unwrap();
    let mut watched: Vec<&str> = lines
        .lines()
        .filter_map(|line| line.strip_prefix("cargo::rerun-if-changed=native/patches/"))
        .collect();
    watched.sort_unstable();
    assert_eq!(
        watched,
        ["B.patch", "a.patch", "b\\c.patch", "m.patch", "z.patch"],
        "{lines}"
    );
    let unnamed = "the name is no UTF-8 or holds a carriage return";
    for name in [&b"\xff.patch"[..], b"c\rd.patch"] {
        let entry = patches.join(OsStr::from_bytes(name));
        std::fs::write(&entry, name).unwrap();
        refused(
            &Path::new("native/patches").join(OsStr::from_bytes(name)),
            unnamed,
        );
        std::fs::remove_file(&entry).unwrap();
    }
    let fifo = patches.join("fifo.patch");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success(), "mkfifo {}", fifo.display());
    let irregular = "the entry is no regular file";
    let writer = offered(&fifo, "read");
    refused(Path::new("native/patches/fifo.patch"), irregular);
    withdrawn(&fifo, writer);
    std::fs::remove_file(&fifo).unwrap();
    std::fs::create_dir(patches.join("held.patch")).unwrap();
    refused(Path::new("native/patches/held.patch"), irregular);
}

/// An install's libdpdk links `-lasan` where that word is one of the words of its static
/// libraries, which the reader of `pkg-config`'s answers gives the build and
/// `native/install.sh record` alike: alone and at either end it is read, and a word that holds
/// those letters beside others, or in capitals, is another library.
#[test]
fn an_asan_install_needs_rust_address_and_an_ordinary_install_takes_rust_only_sanitizers() {
    let words = |text: &str| -> Vec<String> { text.split(' ').map(String::from).collect() };
    let asan_libs = words(
        "-L/opt/asan/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lasan -lm",
    );
    let plain_libs =
        words("-L/usr/local/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lm");
    let (asan_libs, plain_libs) = (asan_libs.as_slice(), plain_libs.as_slice());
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
    for alone in ["-lasan", "-lasan -lm", "-lm -lasan"] {
        assert_eq!(
            sanitizer(&words(alone), &asan_rust),
            Ok(Some("address")),
            "{alone:?}"
        );
    }
    for other in ["-lasan2", "-lm x-lasan", "-lASAN", "-l asan"] {
        assert_eq!(sanitizer(&words(other), &plain_rust), Ok(None), "{other:?}");
    }
}

fn sha256(file: &Path) -> String {
    summed(Command::new("sha256sum").arg(file), file)
}

/// The SHA-256 of the checkout's file `file`, by `sha256sum` over the descriptor that
/// [`checked`] opens, as its standard input.
fn checked_sha256(file: &Path) -> String {
    summed(
        Command::new("sha256sum").stdin(checked(file).unwrap()),
        file,
    )
}

/// The digest that `sum`, a start of `sha256sum` for `file`, prints.
fn summed(sum: &mut Command, file: &Path) -> String {
    let output = sum.output().unwrap();
    assert!(output.status.success(), "sha256sum {}", file.display());
    let line = String::from_utf8(output.stdout).unwrap();
    let digest = line.split_whitespace().next().unwrap();
    assert_eq!(digest.len(), 64, "{line}");
    digest.to_string()
}

fn digests(files: &[PathBuf]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|file| {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            (name, sha256(file))
        })
        .collect()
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

/// `recorded_lineage` models the lineage section of an `install.sh record` result.
fn recorded_lineage(measurement: &str) -> String {
    let patches: Vec<&str> = measurement
        .lines()
        .filter(|line| line.starts_with("Patches: "))
        .collect();
    std::format!("Source: SPDK a DPDK b\n{}\n", patches.join("\n"))
}

const HEAD: &str = "Target: x. Flags: -Inative\nHeader digest: 1\nOutput: 0123456789abcdef\n";

#[test]
fn a_changed_archive_under_unchanged_inputs_keeps_its_lineage() {
    let root = crate::generators_tests::scratch("install-lineage");
    let archives = stand_in_install(&root);
    let measure = || {
        let measured = measured(&root);
        assert!(
            measured.status.success(),
            "{}",
            String::from_utf8_lossy(&measured.stderr)
        );
        String::from_utf8(measured.stdout).unwrap()
    };
    let first = measure();
    let (source, object) = (root.join("y.c"), root.join("y.o"));
    std::fs::write(&source, "int y;\n").unwrap();
    for (program, words) in [
        (
            "cc",
            [
                OsStr::new("-c"),
                source.as_os_str(),
                OsStr::new("-o"),
                object.as_os_str(),
            ]
            .as_slice(),
        ),
        (
            "ar",
            [
                OsStr::new("rcs"),
                archives[1].as_os_str(),
                object.as_os_str(),
            ]
            .as_slice(),
        ),
    ] {
        let made = Command::new(program).args(words).status().unwrap();
        assert!(made.success(), "{program}");
    }
    let second = measure();
    let archive_lines = |measurement: &str| -> Vec<String> {
        let lines = measurement.lines();
        let archives = lines.filter(|line| line.starts_with("Archive: "));
        archives.map(ToString::to_string).collect()
    };
    let (before, after) = (archive_lines(&first), archive_lines(&second));
    assert_eq!(before.len(), archives.len(), "{first}");
    let differing: Vec<_> = before.iter().zip(&after).filter(|(a, b)| a != b).collect();
    assert_eq!(differing.len(), 1, "{first}{second}");
    assert!(differing[0].0.ends_with("  librte_eal.a"), "{first}");
    let lineage = |measurement: &str| {
        let record = std::format!("{HEAD}{}", recorded_lineage(measurement));
        crate::select::lineage(&record).unwrap().unwrap()
    };
    assert_eq!(lineage(&first), lineage(&second));
    let patches = first
        .lines()
        .find_map(|line| line.strip_prefix("Patches: "));
    assert_eq!(Some(lineage(&first).values[1].as_str()), patches, "{first}");
    let whole = std::format!("{HEAD}Source: SPDK a DPDK b\n{first}");
    let refused = crate::select::lineage(&whole).unwrap_err();
    assert!(
        refused.contains("holds a `Build inputs: ` line, which measures one build"),
        "{refused}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_copy_is_held_to_the_one_row_of_its_archive_in_the_lane_s_rows() {
    let (one, other) = ("1".repeat(64), "2".repeat(64));
    let rows = std::format!("Archive: {one}  librte_eal.a\nArchive: {other}  libisal.a\n");
    let lib = Path::new("/opt/spdk/lib");
    assert_eq!(
        crate::select::measured(&rows, lib, "librte_eal.a", &one),
        Ok(())
    );
    assert_eq!(
        crate::select::measured(&rows, lib, "libisal.a", &other),
        Ok(())
    );
    let changed = std::format!(
        "the copy of /opt/spdk/lib/librte_eal.a has the SHA-256 {other}, and the lane measured \
         {one} for that archive, so the archive changed behind the lane's measure"
    );
    assert_eq!(
        crate::select::measured(&rows, lib, "librte_eal.a", &other),
        Err(changed)
    );
    for name in [
        "libspdk_nvme.a",
        "rte_eal.a",
        "librte_eal.a\r",
        "librte_eal",
    ] {
        let unnamed = std::format!(
            "the lane's measure holds no row for /opt/spdk/lib/{name}, which the build copies"
        );
        assert_eq!(
            crate::select::measured(&rows, lib, name, &one),
            Err(unnamed),
            "{name:?}"
        );
    }
    let twice = std::format!("{rows}Archive: {one}  librte_eal.a\n");
    let repeated = "the lane's measure holds two rows for /opt/spdk/lib/librte_eal.a";
    assert_eq!(
        crate::select::measured(&twice, lib, "librte_eal.a", &one),
        Err(repeated.to_string())
    );
}

#[test]
fn the_lane_s_rows_are_held_to_each_staged_copy_where_the_installed_archive_differs() {
    let tree = Tree::new("rows-staged-copy");
    let (lib, staged) = (tree.0.join("lib"), tree.0.join("staged"));
    let names = ["librte_eal.a", "libisal.a"];
    let copies = names.map(|name| (staged.join(name), name.to_string()));
    for (directory, bytes) in [(&lib, "installed "), (&staged, "staged ")] {
        std::fs::create_dir(directory).unwrap();
        for name in names {
            std::fs::write(directory.join(name), std::format!("{bytes}{name}")).unwrap();
        }
    }
    let row = |file: PathBuf, name: &str| std::format!("Archive: {}  {name}\n", sha256(&file));
    let rows = |first: &Path, second: &Path| {
        row(first.join(names[0]), names[0]) + &row(second.join(names[1]), names[1])
    };
    let held = |rows: &str| {
        crate::select::each_measured(rows, &lib, &copies, |file: &Path| Ok(sha256(file)))
    };
    assert_eq!(held(&rows(&staged, &staged)), Ok(()));
    for (state, rows, name) in [
        ("the installed archives' rows", rows(&lib, &lib), names[0]),
        ("the second archive's row", rows(&staged, &lib), names[1]),
    ] {
        let (copy, installed) = (sha256(&staged.join(name)), sha256(&lib.join(name)));
        let changed = std::format!(
            "the copy of {} has the SHA-256 {copy}, and the lane measured {installed} for that \
             archive, so the archive changed behind the lane's measure",
            lib.join(name).display()
        );
        assert_eq!(held(&rows), Err(changed), "{state}");
    }
    let unread = |_: &Path| Err(std::io::Error::other("no read"));
    let reason = std::format!(
        "reading the copy of {}: no read",
        lib.join(names[0]).display()
    );
    let refused = crate::select::each_measured(&rows(&staged, &staged), &lib, &copies, unread);
    assert_eq!(refused, Err(reason));
}

#[test]
fn a_lineage_needs_each_of_its_two_lines_once_and_refuses_a_line_of_a_measurement() {
    assert_eq!(crate::select::lineage(HEAD), Ok(None));
    let (patches, inputs) = ("2".repeat(64), "3".repeat(64));
    let lines = std::format!("Source: SPDK a DPDK b\nPatches: {patches}\n");
    let whole = std::format!("{HEAD}{lines}");
    let lineage = crate::select::lineage(&whole).unwrap().unwrap();
    assert_eq!(
        lineage.values,
        ["SPDK a DPDK b".to_string(), patches.clone()]
    );
    let archive = std::format!("Archive: {}  librte_eal.a\n", "a".repeat(64));
    for (broken, reason) in [
        (
            whole.replace("Source: SPDK a DPDK b\n", ""),
            "`Source: ` 0 times",
        ),
        (whole.clone() + "Patches: x\n", "`Patches: ` 2 times"),
        (
            whole.replace("Source: SPDK a DPDK b", "Source: "),
            "`Source: ` is empty",
        ),
        (
            whole.replace(&patches, "unrecorded"),
            "`Patches: ` names no digest",
        ),
        (
            whole.replace(&patches, "stale"),
            "`Patches: ` names no digest",
        ),
        (
            std::format!("{HEAD}Source: SPDK a DPDK b\n"),
            "`Patches: ` 0 times",
        ),
        (
            std::format!("{whole}Build inputs: {inputs}\n"),
            "holds a `Build inputs: ` line, which measures one build",
        ),
        (
            std::format!("{HEAD}Build inputs: {inputs}\n"),
            "holds a `Build inputs: ` line, which measures one build",
        ),
        (
            whole.clone() + "Compilers: GCC: (GNU) 11.5.0\n",
            "holds a `Compilers: ` line, which measures one build",
        ),
        (
            whole.clone() + "Configure: c\n",
            "holds a `Configure: ` line, which measures one build",
        ),
        (
            whole.clone() + &archive,
            "holds a `Archive: ` line, which measures one build",
        ),
        (
            std::format!("{HEAD}{archive}"),
            "holds a `Archive: ` line, which measures one build",
        ),
        (
            std::format!("{whole}Note: n\rBuild inputs: {inputs}\n"),
            "holds a `Build inputs: ` line, which measures one build",
        ),
        (
            std::format!("{HEAD}Note: n\r{archive}"),
            "holds a `Archive: ` line, which measures one build",
        ),
        (
            std::format!("{whole}Note: n\rPatches: {patches}\n"),
            "`Patches: ` 2 times",
        ),
    ] {
        let refused = crate::select::lineage(&broken).unwrap_err();
        assert!(refused.contains(reason), "{reason}: {refused}");
    }
    for ends in [
        std::format!("{HEAD}Note: n\rSource: SPDK a DPDK b\rPatches: {patches}\n"),
        whole.replace('\n', "\r\n"),
    ] {
        let read = crate::select::lineage(&ends);
        assert_eq!(read, Ok(Some(lineage.clone())), "{ends:?}");
    }
    let root = crate::generators_tests::scratch("install-records");
    let installs = root.join(crate::select::INSTALLS);
    std::fs::create_dir(&installs).unwrap();
    std::fs::write(installs.join("current"), &whole).unwrap();
    let read = recorded(&root).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].lineage, Some(lineage));
    std::fs::write(installs.join("measured"), whole + &archive).unwrap();
    let refused = recorded(&root).unwrap_err().to_string();
    let named = std::format!(
        "{}: the record holds a `Archive: ` line",
        installs.join("measured").display()
    );
    assert!(refused.starts_with(&named), "{refused}");
    std::fs::remove_dir_all(&root).unwrap();
    assert!(
        !self::installs().is_empty(),
        "every checked-in record parses"
    );
}

/// The allocation bound distinguishes counting repeated `Source: ` lines from storing a slice for each.
#[test]
fn a_repeated_lineage_line_is_counted_without_a_list_of_the_record_s_lines() {
    const LINES: usize = 100_000;
    let record = std::format!("{HEAD}{}", "Source: x\n".repeat(LINES));
    let (refused, counted) = crate::heap::asked(|| crate::select::lineage(&record));
    assert_eq!(
        refused,
        Err(std::format!("the lineage records `Source: ` {LINES} times"))
    );
    let (listed, list) = crate::heap::asked(|| record.lines().collect::<Vec<&str>>());
    assert!(listed.len() > LINES, "{}", listed.len());
    assert!(
        counted < LINES && list >= LINES * size_of::<&str>(),
        "the refusal requested {counted} bytes and a list of the lines {list}"
    );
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

fn listed() -> String {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike-tools/src/tools/native_install/prefix.rs");
    let text = std::fs::read_to_string(&source).unwrap();
    let (_, rest) = text.split_once("pub const LISTED: &str = \"").unwrap();
    rest.split_once('"').unwrap().0.to_string()
}

/// `Tree` attempts scratch-directory cleanup even when an assertion unwinds.
struct Tree(PathBuf);

impl Tree {
    fn new(case: &str) -> Self {
        Self(std::fs::canonicalize(crate::generators_tests::scratch(case)).unwrap())
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[track_caller]
fn unlisted(root: &Path, stderr: &str) -> bool {
    let listed = listed();
    assert!(listed.contains('/') && listed.len() > 60, "{listed}");
    if in_list(root) {
        return false;
    }
    assert!(
        stderr.contains("native-install: ") && stderr.contains(" holds the byte `"),
        "the scratch root {} holds a byte outside the tool's list, so a build under it is \
         refused for that byte: {stderr}",
        root.display()
    );
    true
}

fn homes() -> [(&'static str, PathBuf); 2] {
    [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")].map(|(name, default)| {
        let value = std::env::var_os(name).filter(|value| !value.is_empty());
        let home = value.map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("the test process has a HOME"))
                .join(default)
        });
        (name, std::env::current_dir().unwrap().join(home))
    })
}

/// A caller-exported Bash function can shadow a same-named stub, and Bash sources the caller's `BASH_ENV`
/// file before running the script.
/// With `HOME` set to `scratch`, rustup and Cargo locate the toolchain through the paths from `homes()`.
fn cleared(path: &OsStr, scratch: &Path) -> Command {
    let incremental = ["CARGO_INCREMENTAL", "CI", "TF_BUILD"]
        .into_iter()
        .filter_map(|name| std::env::var_os(name).map(|value| (name, value)));
    let mut bash = Command::new("bash");
    bash.env_clear()
        .env("PATH", path)
        .env("HOME", scratch)
        .env("TMPDIR", scratch)
        .env("LC_ALL", "C")
        .envs(homes())
        .envs(incremental);
    bash
}

fn warming(launcher: &Path, scratch: &Path) -> Command {
    let mut bash = cleared(&std::env::var_os("PATH").unwrap(), scratch);
    bash.arg(launcher)
        .args(["native-install", "arm-part", "/dev/null/midr_el1"]);
    bash
}

/// The warm-up builds the tool with the inherited `PATH` before a case can shadow `cc` with a stub.
fn warmed(scratch: &Path) {
    static WARMED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    WARMED.get_or_init(|| {
        let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
        let started = warming(&launcher, scratch).output().unwrap();
        assert!(
            started.status.success(),
            "`install.sh build` starts the tool native-install through scripts/tool.sh: {}",
            String::from_utf8_lossy(&started.stderr)
        );
    });
}

/// A colon in `stub`'s path would split its `PATH` entry, so `bash` panics on one.
fn bash(stub: &Path) -> Command {
    let inherited = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(stub.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .unwrap_or_else(|error| std::panic!("{} cannot stand in PATH: {error}", stub.display()));
    let scratch = stub.parent().unwrap();
    warmed(scratch);
    cleared(&path, scratch)
}

#[test]
#[should_panic(expected = "/scratch:colon/stub cannot stand in PATH")]
fn a_stub_directory_whose_path_holds_a_colon_is_refused() {
    let _ = bash(Path::new("/scratch:colon/stub"));
}

/// `launched` returns the environment that the stand-in launcher of `command` prints.
fn launched(mut command: Command) -> BTreeMap<OsString, OsString> {
    use std::os::unix::ffi::OsStringExt;
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let cut = entry.iter().position(|byte| *byte == b'=').unwrap();
            let (name, value) = (entry[..cut].to_vec(), entry[cut + 1..].to_vec());
            (OsString::from_vec(name), OsString::from_vec(value))
        })
        .collect()
}

/// The warm-up's launcher and a case's launcher see one environment apart from the stub directory on the
/// case's `PATH`, so the first case can reuse the warm-up build.
#[test]
fn the_warm_up_starts_the_launcher_in_a_case_s_environment_with_the_inherited_path() {
    let tree = Tree::new("install-warm-up");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    executable(root, "launcher", "env -0\n");
    let launcher = root.join("launcher");
    let inherited = std::env::var_os("PATH").unwrap();
    let warm = launched(warming(&launcher, root));
    let mut case = bash(&stub);
    case.arg(&launcher);
    let case = launched(case);
    let ahead = std::env::join_paths(
        std::iter::once(stub.clone()).chain(std::env::split_paths(&inherited)),
    )
    .unwrap();
    // A failure prints the names alone: a value of the test process's environment can be a secret.
    let differing: BTreeSet<&OsString> = warm
        .keys()
        .chain(case.keys())
        .filter(|name| warm.get(*name) != case.get(*name))
        .collect();
    assert_eq!(differing, BTreeSet::from([&OsString::from("PATH")]));
    let path = OsStr::new("PATH");
    assert!(warm.get(path) == Some(&inherited), "the warm-up's PATH");
    assert!(case.get(path) == Some(&ahead), "the case's PATH");
    for name in ["HOME", "TMPDIR"] {
        assert!(
            warm.get(OsStr::new(name))
                .is_some_and(|value| value == root),
            "{name}"
        );
    }
}

const HOST_PROGRAMS: [&str; 4] = ["meson", "ninja", "autoreconf", "nasm"];

/// `host_stubs` stubs the programs whose version `native/install.sh build` reads ahead of its clone, and
/// a package query `rpm` that names every package installed, so `build` tells the module of its DPDK
/// build present on a host that holds none. Its `pkg-config` knows each package `build` asks for
/// ahead of its clone, by the query `--exists`, and answers no other query: the host's own may be
/// a script that asks `rpm` for its platform, which the stub beside it does not name.
fn host_stubs(stub: &Path) {
    for program in HOST_PROGRAMS {
        executable(stub, program, &std::format!("echo 'stub {program} 1.0'\n"));
    }
    executable(stub, "rpm", "exit 0\n");
    executable(stub, "pkg-config", "[ \"$1\" = --exists ]\n");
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
/// The `git` stub reports the script's pinned commits, so the build's commit check passes. When
/// `STUB_WORDS` is nonempty, it appends a `sha256sum` line for the final operand of each
/// `git apply` call to `$STUB_WORDS/applied`.
fn build_stubs(stub: &Path, configure: &str, make: &str) {
    host_stubs(stub);
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    executable(
        stub,
        "git",
        &std::format!(
            "[ -z \"${{STUB_WORDS-}}\" ] || printf '%s\\n' \"$*\" >> \"$STUB_WORDS/git\"\n\
             case \"$*\" in\n  clone*) touch \"$(dirname \"$0\")/cloned\"; mkdir -p \"${{@: -1}}\"; \
             cp \"$(dirname \"$0\")/configure\" \"${{@: -1}}/configure\" ;;\n  \
             *\\ apply\\ *) [ -z \"${{STUB_WORDS-}}\" ] \
             || sha256sum \"${{@: -1}}\" >> \"$STUB_WORDS/applied\" ;;\n  \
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
    let tree = Tree::new("install-build-inputs");
    let root = &tree.0;
    let (stub, prefix) = (root.join("stub"), root.join("prefix"));
    std::fs::create_dir(&stub).unwrap();
    let script = script();
    build_stubs(&stub, "", "");
    executable(&stub, "stubclang", "echo 'stub clang 2.0'\n");
    let built = bash(&stub)
        .arg(&script)
        .arg("build")
        .arg(&prefix)
        .env("CC", "stubclang")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&built.stderr);
    if unlisted(root, &stderr) {
        return;
    }
    let inputs = std::fs::read_to_string(prefix.join("share/spdk-sys/build-inputs.txt"))
        .unwrap_or_else(|error| std::panic!("{error}: {stderr}"));
    assert!(
        inputs.contains("\ncc stub clang 2.0\n"),
        "the compiler line names the compiler CC selects:\n{inputs}"
    );
    assert!(inputs.contains("\nenv CC=stubclang "), "{inputs}");
}

/// `documented_recipe` returns the expected configure options and `DPDKBUILD_FLAGS` and `DPDK_DRIVERS`
/// assignments.
fn documented_recipe() -> (Vec<String>, String, String) {
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    let (_, rest) = text.split_once("//! ./configure ").unwrap();
    let (block, install) = rest.split_once("//! sudo make install").unwrap();
    assert_eq!(
        install.lines().next(),
        Some(" setup_cmd=true"),
        "the manual recipe installs with other words than `make install setup_cmd=true`"
    );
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

const CONFIGURE_STUB: &str = "printf '%s\\n' \"$@\" > \"$TMPDIR/words/configure\"\n\
    printf '%s\\n' \"${CC-}\" >> \"$TMPDIR/words/cc\"\n";
const MAKE_STUB: &str = "printf '%s\\n' \"${CC-}\" >> \"$TMPDIR/words/cc\"\n\
    [ \"${1:-}\" = install ] || printf '%s\\n' \"$@\" > \"$TMPDIR/words/make\"\n";

/// The line of `build-inputs.txt` that states the prefix map of a build.
const MAP_LINE: &str =
    "map -ffile-prefix-map=TREE=/spdk-sys-build -fdebug-prefix-map=TREE=/spdk-sys-build\n";

/// `mapped_trees` returns each directory that `map` names as `/spdk-sys-build`. It panics unless
/// `map` holds `-ffile-prefix-map` and `-fdebug-prefix-map`, in that order, for each directory.
fn mapped_trees(map: &str) -> Vec<PathBuf> {
    let flags: Vec<&str> = map.split(' ').collect();
    assert!(flags.len().is_multiple_of(2), "{map}");
    flags
        .chunks(2)
        .map(|pair| {
            let tree = pair[0]
                .strip_prefix("-ffile-prefix-map=")
                .and_then(|rest| rest.strip_suffix("=/spdk-sys-build"))
                .unwrap_or_else(|| std::panic!("{map}"));
            let debug = std::format!("-fdebug-prefix-map={tree}=/spdk-sys-build");
            assert_eq!(pair[1], debug, "{map}");
            PathBuf::from(tree)
        })
        .collect()
}

fn read_if_present(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => std::panic!("{}: {error}", path.display()),
    }
}

struct Built {
    success: bool,
    code: Option<i32>,
    cloned: bool,
    configure: Option<Vec<String>>,
    make: Option<Vec<String>>,
    /// The directories that the prefix map of `make`'s `CXX` word names.
    trees: Vec<PathBuf>,
    inputs: Option<String>,
    prefix: PathBuf,
    stdout: String,
    stderr: String,
}

struct Start<'a> {
    script: PathBuf,
    variables: &'a [(&'a str, &'a OsStr)],
    directory: Option<&'a Path>,
}

impl Start<'_> {
    fn plain() -> Self {
        Start {
            script: script(),
            variables: &[],
            directory: None,
        }
    }
}

/// The script reads `MIDR_EL1` from a fixed sysfs path, so `built` sources the script and rebinds
/// that variable before it calls `build`. `None` leaves the path naming no file, as on x86-64.
fn built(root: &Path, case: &str, midr: Option<&[u8]>) -> Built {
    let dir = root.join(case);
    std::fs::create_dir(&dir).unwrap();
    let prefix = dir.join("prefix");
    built_at(root, &dir, &prefix, midr)
}

fn built_at(root: &Path, dir: &Path, prefix: &Path, midr: Option<&[u8]>) -> Built {
    built_as(root, dir, prefix, midr, &Start::plain())
}

fn built_as(root: &Path, dir: &Path, prefix: &Path, midr: Option<&[u8]>, start: &Start) -> Built {
    built_under(root, dir, prefix, midr, start, "")
}

/// With a nonempty `signals`, `setsid` makes the shell the leader of a process group, and
/// `env --default-signal` resets the dispositions `signals` names, so Bash can trap signals the test
/// process ignores.
fn built_under(
    root: &Path,
    dir: &Path,
    prefix: &Path,
    midr: Option<&[u8]>,
    start: &Start,
    signals: &str,
) -> Built {
    let stub = root.join("stub");
    let register = dir.join("midr_el1");
    if let Some(midr) = midr {
        std::fs::write(&register, midr).unwrap();
    }
    let cloned = stub.join("cloned");
    assert!(read_if_present(&cloned).is_none(), "an earlier case cloned");
    // `build` passes the tool's `KEPT` variables to `configure` and `make`.
    // The link `words` under `TMPDIR` names this case's directory.
    let words = root.join("words");
    match std::fs::remove_file(&words) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            std::panic!("{}: {error}", words.display())
        }
        _ => {}
    }
    std::os::unix::fs::symlink(dir, &words).unwrap();
    let text = r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#;
    let through = r#"exec setsid --wait env "--default-signal=$0" bash "$@""#;
    let mut command = bash(&stub);
    if signals.is_empty() {
        command.args(["-c", text]);
    } else {
        command.args(["-c", through, signals, "-c", text]);
    }
    command
        .arg(&start.script)
        .arg(&register)
        .arg(prefix)
        .env("STUB_WORDS", dir)
        .envs(start.variables.iter().copied());
    if let Some(directory) = start.directory {
        command.current_dir(directory);
    }
    let output = command.output().unwrap();
    let words = |name: &str| {
        read_if_present(&dir.join(name))
            .map(|text| text.lines().map(ToString::to_string).collect::<Vec<_>>())
    };
    let mut make = words("make");
    let map = make.as_mut().map(|words| {
        let word = words.pop().unwrap_or_default();
        match word.strip_prefix("CXX=c++ ") {
            Some(map) => map.to_string(),
            None => {
                std::panic!("make's last word is `{word}`, which is no C++ compiler with a map")
            }
        }
    });
    if let Some(map) = &map {
        let named = start.variables.iter().find(|(name, _)| *name == "CC");
        let cc = named.map_or("cc".into(), |(_, value)| value.to_string_lossy());
        for compiler in words("cc").unwrap_or_default() {
            let mapped = std::format!("{cc} {map}");
            assert_eq!(compiler, mapped, "the CC of configure and make");
        }
    }
    let built = Built {
        success: output.status.success(),
        code: output.status.code(),
        cloned: read_if_present(&cloned).is_some(),
        configure: words("configure"),
        make,
        trees: map.as_deref().map(mapped_trees).unwrap_or_default(),
        inputs: read_if_present(&prefix.join("share/spdk-sys/build-inputs.txt")),
        prefix: prefix.to_path_buf(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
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
    let tree = Tree::new("install-platform");
    let root = &tree.0;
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
        let built = built(root, case, midr);
        if unlisted(root, &built.stderr) {
            continue;
        }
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
        let [drawn] = &built.trees[..] else {
            std::panic!("{case}: the map names {:?}", built.trees);
        };
        assert_eq!(drawn.parent(), Some(root.as_path()), "{case}");
        let name = drawn
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or_default();
        let letters = name.strip_prefix("tmp.").unwrap_or_default();
        assert!(
            letters.len() == 10 && letters.bytes().all(|byte| byte.is_ascii_alphanumeric()),
            "{case}: the map names {name}, which is no name of `mktemp -d`"
        );
        let mut inputs: String = configure
            .iter()
            .map(|option| std::format!("configure {option}\n"))
            .collect();
        inputs.push_str(&std::format!(
            "make {flags}\nmake {drivers}\ncc stub cc 1.0\nenv CC= CFLAGS= LDFLAGS=\n{MAP_LINE}"
        ));
        assert_eq!(built.inputs.as_deref(), Some(inputs.as_str()), "{case}");
    }
    executable(&stub, "tr", "echo 0x00000000410fd841\n");
    let stood_in = built(root, "stand-in-tr", Some(b"0x00000000410fd4f1\n"));
    std::fs::remove_file(stub.join("tr")).unwrap();
    if !unlisted(root, &stood_in.stderr) {
        let make = ["-j1".to_string(), flags.clone(), drivers.clone()];
        assert_eq!(
            stood_in.make.as_deref(),
            Some(&make[..]),
            "a `tr` on PATH that prints part 0xd84 over a part 0xd4f register: {}",
            stood_in.stderr
        );
    }
    let dir = root.join("spelled");
    std::fs::create_dir(&dir).unwrap();
    let (spelled, resolved) = (dir.join("./prefix"), dir.join("prefix"));
    let renamed = built_at(root, &dir, &spelled, None);
    if !unlisted(root, &renamed.stderr) {
        let option = std::format!("--prefix={}", resolved.display());
        let configure = renamed.configure.unwrap_or_default();
        assert_eq!(configure.last(), Some(&option), "{}", renamed.stderr);
        let inputs = renamed.inputs.unwrap_or_default();
        let named = std::format!(
            "configure {option}\nmake {flags}\nmake {drivers}\ncc stub cc 1.0\nenv CC= CFLAGS= LDFLAGS=\n\
             {MAP_LINE}prefix {} resolves to {}\n",
            spelled.display(),
            resolved.display()
        );
        assert!(inputs.ends_with(&named), "{inputs}");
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
        let built = built(root, case, Some(midr));
        assert!(!built.success, "{case}: the build exited 0");
        if unlisted(root, &built.stderr) {
            continue;
        }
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
}

/// `native/install.sh measure` prints the SHA-256 of the build inputs that the build of part 0xd84
/// records. `measure` prints `stale` for each build-input variation listed below.
#[test]
fn measure_reads_the_build_inputs_of_a_part_0xd84_build_as_current() {
    let (options, flags, drivers) = documented_recipe();
    let tree = Tree::new("install-platform-inputs");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let recorded = built(root, "neoverse-v3", Some(b"0x00000000410fd841\n"));
    if unlisted(root, &recorded.stderr) {
        return;
    }
    let recorded = recorded.inputs.unwrap();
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
            altered(&platform, &std::format!("make {flags} -Dplatform=v2\0\n")),
            true,
        ),
        (
            "with the platform alone",
            altered(&platform, "make DPDKBUILD_FLAGS=-Dplatform=v2\n"),
            true,
        ),
        ("without the driver line", altered(&driver_line, ""), true),
        (
            "with a NUL byte behind the driver line",
            altered(&driver_line, &std::format!("make {drivers}\0\n")),
            true,
        ),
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
            sha256(&inputs)
        };
        let values: Vec<&str> = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("Build inputs: "))
            .collect();
        assert_eq!(values, [expected.as_str()], "{name}: {stdout}");
    }
}

/// `native/install.sh` runs from `crates/spdk-sys`, so a relative PREFIX, LIBDIR, INCLUDEDIR or DIR would
/// resolve against that directory and, for `build`, reach SPDK's `configure` from the build tree; a
/// `--prefix` or `--libdir` among the configure options would move the installation away from the PREFIX
/// the build then measures; and `measure` hashes every archive under `PREFIX/lib`, so an occupied PREFIX
/// would lend an earlier install's archives to this build's lineage. The script refuses each before it
/// clones, measures or writes anything. `build` checks `--prefix` and `--libdir` before validating
/// `PREFIX`, so a relative PREFIX with either option gets the option's refusal.
#[test]
fn a_relative_path_a_destination_override_or_an_occupied_prefix_is_refused_before_any_work() {
    let tree = Tree::new("install-refusals");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh");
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
        (
            &["build", "opt/spdk", "--prefix=/elsewhere"],
            "the configure option --prefix=/elsewhere moves the installation away from PREFIX",
        ),
        (
            &[
                "build",
                "opt/spdk",
                "--enable-asan",
                "--libdir=/elsewhere/lib",
            ],
            "the configure option --libdir=/elsewhere/lib moves the installation away from PREFIX",
        ),
    ] {
        let refused = bash(&stub).arg(&script).args(args).output().unwrap();
        let stderr = std::string::String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{args:?}: {stderr}");
        assert!(stderr.contains(reason), "{args:?}: {stderr}");
    }
    let occupied = root.join("occupied");
    std::fs::create_dir_all(occupied.join("lib")).unwrap();
    std::fs::write(occupied.join("lib/librte_net_stale.a"), "!<arch>\n").unwrap();
    let refused = bash(&stub)
        .arg(&script)
        .arg("build")
        .arg(&occupied)
        .output()
        .unwrap();
    let stderr = std::string::String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{stderr}");
    assert!(
        unlisted(root, &stderr)
            || stderr.contains(&std::format!(
                "{} is occupied; the controlled build installs into an empty PREFIX",
                occupied.display()
            )),
        "{stderr}"
    );
    assert_eq!(read_if_present(&called), None, "a refused build called git");
}

/// `recording_git` stubs the programs `native/install.sh build` starts ahead of its clone and a
/// `git` that appends its words to the returned file and fails. Its `cc` exits 0 for every
/// start, the probes of the build host's lookups among them, as the `pkg-config` of
/// [`host_stubs`] answers the package's: a build that reaches the clone has read no header and
/// no library of the test host, so a host that lacks one of them reaches the clone as well.
fn recording_git(stub: &Path) -> PathBuf {
    host_stubs(stub);
    executable(stub, "cc", "echo 'stub cc 1.0'\n");
    executable(
        stub,
        "git",
        "printf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/called\"\nexit 1\n",
    );
    stub.join("called")
}

enum Answer {
    ReachesClone,
    Refused(String),
}

#[test]
fn the_build_reaches_git_clone_for_an_absent_or_empty_prefix_and_refuses_every_other_before_it() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("install-prefix");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    std::fs::create_dir(root.join("empty")).unwrap();
    symlink("empty", root.join("link-to-empty")).unwrap();
    std::fs::create_dir(root.join("hidden-entry")).unwrap();
    std::fs::write(root.join("hidden-entry/.keep"), "").unwrap();
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    let no_toolchains = root.join("no-toolchains");
    std::fs::create_dir(&no_toolchains).unwrap();
    let register = root.join("no-register");
    // The stub's `git clone` fails, so a build that reaches it exits nonzero as a refused build does.
    let built = |prefix: &Path, variables: &[(&str, &Path)]| {
        let output = bash(&stub)
            .args([
                "-c",
                r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
            ])
            .arg(script())
            .arg(&register)
            .arg(prefix)
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let words = read_if_present(&called);
        if words.is_some() {
            std::fs::remove_file(&called).unwrap();
        }
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success(), "{}: {stderr}", prefix.display());
        (output.status.code(), words, stderr)
    };
    let judged = |name: &str, answer: Answer| {
        let (_, words, stderr) = built(&root.join(name), &[]);
        if unlisted(root, &stderr) {
            assert_eq!(words, None, "{name}: the refused build called git");
            return;
        }
        match answer {
            Answer::ReachesClone => {
                let words = words.unwrap_or_default();
                assert!(
                    words.starts_with("clone ") && words.lines().count() == 1,
                    "{name}: git was called with {words:?}: {stderr}"
                );
                assert!(!stderr.contains("native-install:"), "{name}: {stderr}");
            }
            Answer::Refused(reason) => {
                assert_eq!(words, None, "{name}: the refused build called git");
                let line = std::format!("native-install: {reason}");
                assert!(stderr.contains(&line), "{name}: {stderr}");
            }
        }
    };
    let shown = root.display();
    let refused = |tail: &str| Answer::Refused(std::format!("{shown}/{tail}"));
    let occupied = "hidden-entry is occupied; the controlled build installs into an empty PREFIX";
    let long = "n".repeat(256);
    for (name, answer) in [
        ("absent", Answer::ReachesClone),
        ("empty", Answer::ReachesClone),
        ("link-to-empty", Answer::ReachesClone),
        ("empty/.", Answer::ReachesClone),
        ("empty//.", Answer::ReachesClone),
        ("empty//absent", Answer::ReachesClone),
        ("hidden-entry", refused(occupied)),
        ("hidden-entry/.", refused(occupied)),
        (
            "link-to-nothing",
            refused("link-to-nothing names an entry that resolves to none: "),
        ),
        (
            "stub/git",
            refused(
                "stub/git is no directory; the controlled build installs into an empty directory",
            ),
        ),
        (
            "absent-parent/under",
            refused(&std::format!(
                "absent-parent/under names no entry, and its parent {shown}/absent-parent cannot be resolved: "
            )),
        ),
        (
            "absent/../hidden-entry",
            refused(&std::format!(
                "absent/../hidden-entry names no entry, and its parent {shown}/absent/.. cannot be resolved: "
            )),
        ),
        (
            "absent/.",
            refused("absent/. names no entry and ends in an empty component, `.` or `..`; "),
        ),
        (
            long.as_str(),
            refused(&std::format!("{long} cannot be resolved: ")),
        ),
        ("a$b", refused("a$b holds the byte `$`; ")),
        ("a\\b", refused("a\\\\b holds the byte `\\\\`; ")),
        ("a&b", refused("a&b holds the byte `&`; ")),
        ("a#b", refused("a#b holds the byte `#`; ")),
    ] {
        judged(name, answer);
    }
    executable(&stub, "ls", "exit 0\n");
    judged("hidden-entry", refused(occupied));
    std::fs::remove_file(stub.join("ls")).unwrap();
    let toolchains = [("RUSTUP_HOME", no_toolchains.as_path())];
    let (code, words, stderr) = built(&root.join("absent"), &toolchains);
    assert_eq!((code, words), (Some(127), None), "{stderr}");
    assert!(stderr.contains("tool.sh: "), "{stderr}");
    assert!(!root.join("absent").exists());
    assert!(
        std::fs::read_dir(root.join("empty"))
            .unwrap()
            .next()
            .is_none()
    );
}

/// `/proc/self/mem` opens as a regular file, and a read at its start fails with `EIO` in a process
/// whose address 0 is unmapped.
fn unreadable_file() -> Option<&'static Path> {
    use std::io::Read;
    let memory = Path::new("/proc/self/mem");
    let fails = std::fs::File::open(memory).is_ok_and(|mut opened| {
        opened.metadata().is_ok_and(|found| found.is_file()) && opened.read(&mut [0]).is_err()
    });
    fails.then_some(memory)
}

/// The stand-in supplies a fixed `prefix` reply and delegates `arm-part` to the project's
/// `scripts/tool.sh` to exercise the register reader.
#[test]
fn the_build_stops_before_git_clone_when_the_read_of_midr_el1_fails() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("install-register");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    let copy = under_a_stand_in_launcher(root);
    executable(
        &root.join("checkout/scripts"),
        "tool.sh",
        "case $2 in\n  arm-part) printf '%s\\n' \"$3\" >> \"$REPLIES/read\"; exec bash \"$LAUNCHER\" \"$@\" ;;\n  \
         *) cat \"$REPLIES/$2\" ;;\nesac\n",
    );
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let replies = root.join("replies");
    std::fs::create_dir(&replies).unwrap();
    let prefix = "/kestrike-stand-in/prefix";
    std::fs::write(
        replies.join("prefix"),
        std::format!("{prefix}\nparent 2049 131\n"),
    )
    .unwrap();
    std::fs::write(replies.join("cleared"), "stand-in cc 1.0\n").unwrap();
    std::fs::write(replies.join("scratch"), "").unwrap();
    std::fs::write(replies.join("lookups"), "").unwrap();
    let readable = root.join("midr_el1");
    std::fs::write(&readable, "0x00000000410fd841\n").unwrap();
    symlink("link-to-itself", root.join("link-to-itself")).unwrap();
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    let mut registers = std::vec![
        (readable, None),
        (root.join("link-to-itself"), Some("")),
        (root.join("link-to-nothing"), Some("")),
    ];
    match unreadable_file() {
        Some(memory) => registers.push((memory.to_path_buf(), Some("(os error 5)"))),
        None => std::eprintln!(
            "the_build_stops_before_git_clone_when_the_read_of_midr_el1_fails: the row of a read \
             that fails behind its open is skipped: this host gives no /proc/self/mem that opens \
             as a regular file and fails a read at its start"
        ),
    }
    for (register, ending) in registers {
        let name = register.display();
        let output = bash(&stub)
            .args([
                "-c",
                r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
            ])
            .arg(&copy)
            .arg(&register)
            .arg(prefix)
            .env("REPLIES", &replies)
            .env("LAUNCHER", &launcher)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}: {stderr}");
        let read = replies.join("read");
        assert_eq!(
            read_if_present(&read),
            Some(std::format!("{name}\n")),
            "{name}: the build starts one read, of this register: {stderr}"
        );
        std::fs::remove_file(&read).unwrap();
        let Some(ending) = ending else {
            let words = read_if_present(&called).unwrap_or_default();
            assert!(
                words.starts_with("clone "),
                "{name}: a build over a register it reads reaches git clone: {words:?}: {stderr}"
            );
            std::fs::remove_file(&called).unwrap();
            continue;
        };
        let line = std::format!("native-install: reading {name} failed: ");
        let reason = stderr
            .split_once(&line)
            .and_then(|(_, reason)| reason.lines().next());
        assert!(
            reason.is_some_and(|read| read.ends_with(ending)),
            "{name}: the tool's refusal of the read ends in {ending:?}: {stderr}"
        );
        assert_eq!(
            read_if_present(&called),
            None,
            "{name}: the refused build called git"
        );
    }
}

fn in_list(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let listed = listed();
    path.as_os_str()
        .as_bytes()
        .iter()
        .all(|byte| listed.as_bytes().contains(byte))
}

/// Bash looks a relative `cd` operand up in `CDPATH` first and prints the directory it takes there.
/// `build` reads the launcher and the patches relative to `crates/spdk-sys`, so another tree on
/// `CDPATH` would supply both.
#[test]
fn the_build_reads_its_launcher_and_patches_from_its_own_checkout_under_a_cdpath() {
    let tree = Tree::new("install-cdpath");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let decoy = root.join("decoy");
    let native = decoy.join("crates/spdk-sys/native");
    std::fs::create_dir_all(native.join("patches")).unwrap();
    std::fs::write(native.join("patches/0000-decoy.patch"), "").unwrap();
    std::fs::create_dir(decoy.join("scripts")).unwrap();
    executable(
        &decoy.join("scripts"),
        "tool.sh",
        "touch \"$(dirname \"$0\")/started\"\n[ \"$2\" != prefix ] || printf '%s\\n' \"$3\"\n",
    );
    let dir = root.join("case");
    std::fs::create_dir(&dir).unwrap();
    let manifest = std::fs::canonicalize(env!("CARGO_MANIFEST_DIR")).unwrap();
    let top = manifest.parent().and_then(Path::parent).unwrap();
    let start = Start {
        script: PathBuf::from("crates/spdk-sys/native/install.sh"),
        variables: &[("CDPATH", decoy.as_os_str())],
        directory: Some(top),
    };
    let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
    assert!(
        !decoy.join("scripts/started").exists(),
        "the build started the launcher of the tree on CDPATH: {}",
        built.stderr
    );
    assert!(
        !built.stdout.contains(&*decoy.to_string_lossy()),
        "the build printed a directory of CDPATH: {}",
        built.stdout
    );
    if unlisted(root, &built.stderr) {
        return;
    }
    let mut patches: Vec<PathBuf> = std::fs::read_dir(manifest.join("native/patches"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    patches.sort();
    assert!(!patches.is_empty());
    let expected: Vec<(String, String)> = patches
        .iter()
        .map(|patch| {
            let name = patch.file_name().unwrap().to_string_lossy().into_owned();
            (name, checked_sha256(patch))
        })
        .collect();
    let applied: Vec<(String, String)> = read_if_present(&dir.join("applied"))
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let (digest, path) = line.split_once("  ").unwrap();
            let name = Path::new(path).file_name().unwrap().to_string_lossy();
            (name.into_owned(), digest.to_string())
        })
        .collect();
    assert_eq!(applied, expected, "{}", built.stderr);
}

/// Returns the standard output of `bash` started on `words` in `krate`. `cdpath` sets Bash's `CDPATH`, and
/// `None` clears the inherited value. The caller's `BASH_ENV` is cleared, as `native/install.sh` clears it
/// ahead of the launcher, so a start file that prints adds nothing to the output.
fn printed(krate: &Path, words: &[&OsStr], cdpath: Option<&Path>) -> String {
    let mut command = Command::new("bash");
    command
        .args(words)
        .current_dir(krate)
        .env_remove("CDPATH")
        .env_remove("BASH_ENV");
    if let Some(cdpath) = cdpath {
        command.env("CDPATH", cdpath);
    }
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{words:?} under {cdpath:?}: {stderr}"
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Returns true where `text` is `digits` hexadecimal digits followed by one newline.
fn one_digest(text: &str, digits: usize) -> bool {
    text.strip_suffix('\n').is_some_and(|line| {
        line.len() == digits && line.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// The build script, `regenerate.sh` and `record` start `native/header-digest.sh` by that relative
/// path and compare the one line it prints, so a `CDPATH` of the caller changes neither the
/// bindings it reads nor its output.
#[test]
fn the_header_digest_reads_its_own_bindings_under_a_cdpath() {
    let tree = Tree::new("header-digest-cdpath");
    let root = &tree.0;
    let (krate, decoy, include) = (root.join("crate"), root.join("decoy"), root.join("include"));
    std::fs::create_dir(&include).unwrap();
    for (dir, header) in [(&krate, "own.h"), (&decoy, "other.h")] {
        std::fs::create_dir_all(dir.join("native")).unwrap();
        let bindings = std::format!("#include <{header}>\n");
        std::fs::write(dir.join("native/bindings.h"), bindings).unwrap();
        std::fs::write(include.join(header), std::format!("int {header:.3};\n")).unwrap();
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/header-digest.sh");
    std::fs::copy(script, krate.join("native/header-digest.sh")).unwrap();
    let flag = std::format!("-I{}", include.display());
    let words = [
        OsStr::new("native/header-digest.sh"),
        include.as_os_str(),
        OsStr::new(&flag),
    ];
    let plain = printed(&krate, &words, None);
    assert!(one_digest(&plain, 64), "{plain:?}");
    assert_eq!(printed(&krate, &words, Some(&decoy)), plain);
}

/// A compiler names a dependency under the path it opened, and GCC shortens a system header's
/// path to its physical one. For an `includedir` spelled through a link the digest covers the
/// headers named under either path, each by its path relative to `includedir`, and a run whose
/// compiler names no header under either stops with a message in place of a digest.
#[test]
fn the_header_digest_keeps_the_headers_the_compiler_names_under_the_physical_include_path() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("header-digest-physical");
    let root = &tree.0;
    let (krate, stub) = (root.join("crate"), root.join("stub"));
    let include = root.join("install.d/include");
    for dir in [&krate.join("native"), &stub, &include.join("sub")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    symlink("install.d", root.join("link")).unwrap();
    let spelled = root.join("link/include");
    std::fs::write(krate.join("native/bindings.h"), "").unwrap();
    std::fs::write(include.join("a.h"), "int a;\n").unwrap();
    std::fs::write(include.join("sub/b.h"), "int b;\n").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/header-digest.sh");
    std::fs::copy(script, krate.join("native/header-digest.sh")).unwrap();
    // The stand-in compiler prints the dependency line of the file `deps` beside it.
    executable(
        &stub,
        "cc",
        &std::format!("{GCC}cat \"$(dirname \"$0\")/deps\"\n"),
    );
    let path = std::env::join_paths(
        std::iter::once(stub.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let digest = |deps: &str| {
        std::fs::write(stub.join("deps"), deps).unwrap();
        Command::new("bash")
            .arg("native/header-digest.sh")
            .arg(&spelled)
            .current_dir(&krate)
            .env_remove("CDPATH")
            .env_remove("BASH_ENV")
            .env("PATH", &path)
            .output()
            .unwrap()
    };
    let named = |under: &Path| {
        std::format!(
            "x: native/bindings.h {0}/a.h \\\n {0}/sub/b.h /usr/include/stdint.h\n",
            under.display()
        )
    };
    let by_spelling = digest(&named(&spelled));
    let stdout = String::from_utf8(by_spelling.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&by_spelling.stderr);
    assert!(
        by_spelling.status.success() && one_digest(&stdout, 64),
        "{stdout:?}: {stderr}"
    );
    // The digest covers each name record, its NUL and the header's bytes, in byte order of the names.
    std::fs::write(root.join("records"), b"a.h\0int a;\nsub/b.h\0int b;\n").unwrap();
    let hashed = Command::new("sha256sum")
        .arg(root.join("records"))
        .output()
        .unwrap();
    let expected = String::from_utf8(hashed.stdout).unwrap();
    assert_eq!(stdout.trim_end(), expected.split(' ').next().unwrap());
    let by_physical = digest(&named(&include));
    let stderr = String::from_utf8_lossy(&by_physical.stderr);
    assert!(by_physical.status.success(), "{stderr}");
    assert_eq!(String::from_utf8(by_physical.stdout).unwrap(), stdout);
    let mixed = std::format!(
        "x: native/bindings.h {}/sub/b.h {}/a.h\n",
        include.display(),
        spelled.display()
    );
    assert_eq!(String::from_utf8(digest(&mixed).stdout).unwrap(), stdout);
    let none = digest("x: native/bindings.h /usr/include/stdint.h\n");
    assert_eq!(none.status.code(), Some(1));
    assert!(
        none.stdout.is_empty(),
        "the run without a header printed a digest"
    );
    let message = std::format!(
        "header-digest.sh: the compiler names no header of native/bindings.h under {} or {}\n",
        spelled.display(),
        include.display()
    );
    assert_eq!(String::from_utf8_lossy(&none.stderr), message);
}

/// `reached` returns the headers under the include root `includedir` that the host's `cc` names
/// for `source` of `native/` under the install's flags, each by its path below that root. The
/// compiler starts under `PATH`, `HOME` and `TMPDIR` alone, as the header digest's does, with
/// `-Inative` and the build's copy of the output ahead of the install's flags, as the shim's
/// compile searches, and a header it names under the root's physical path counts as one under
/// the root.
fn reached(source: &str, includedir: &str, cflags: &[String]) -> BTreeSet<String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let generated = std::format!("-I{}", env!("SPDK_SYS_GENERATED"));
    let kept = ["PATH", "HOME", "TMPDIR"]
        .into_iter()
        .filter_map(|name| std::env::var_os(name).map(|value| (name, value)));
    let listed = Command::new("cc")
        .env_clear()
        .envs(kept)
        .args(["-Inative", &generated])
        .args(cflags)
        .args(["-M", "-MT", "x"])
        .arg(Path::new("native").join(source))
        .current_dir(manifest)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert!(listed.status.success(), "{source}: {stderr}");
    let physical = std::fs::canonicalize(includedir).unwrap();
    let roots = [Path::new(includedir), physical.as_path()];
    String::from_utf8(listed.stdout)
        .unwrap()
        .split(|byte: char| byte.is_whitespace() || byte == '\\')
        .filter_map(|name| {
            let below = roots
                .iter()
                .find_map(|root| Path::new(name).strip_prefix(root).ok())?;
            Some(below.to_str().unwrap().to_string())
        })
        .collect()
}

/// The header digest covers the headers `native/bindings.h` reaches, and the C sources under
/// `native/` compile against further headers of the install. `docs/agents/tools.md` names those
/// as outside the digest: the names its paragraph holds are the ones the host's compiler gives
/// for the C sources and not for `bindings.h`, under the flags of the host's install.
#[test]
fn the_guide_names_each_header_the_shim_reaches_outside_the_header_digest() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let install = crate::generated_tests::install_answers();
    let (includedir, cflags) = (install.includedir.as_str(), install.cflags);
    let digested = reached("bindings.h", includedir, &cflags);
    assert!(
        digested.contains("spdk/nvme.h"),
        "the compiler names no header of bindings.h under {includedir}: {digested:?}"
    );
    let mut sources: Vec<String> = std::fs::read_dir(manifest.join("native"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".c"))
        .collect();
    sources.sort();
    assert!(
        sources.len() >= 6,
        "native/ holds the C sources {sources:?}"
    );
    let outside: BTreeSet<String> = sources
        .iter()
        .flat_map(|source| reached(source, includedir, &cflags))
        .filter(|header| !digested.contains(header))
        .collect();
    let guide = std::fs::read_to_string(manifest.join("../../docs/agents/tools.md")).unwrap();
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let opens = "headers of the install stand outside the digest:";
    let closes = "changes no record's header digest.";
    let stated = guide
        .split_once(opens)
        .and_then(|(_, rest)| rest.split_once(closes))
        .map(|(paragraph, _)| paragraph)
        .expect("the tools guide names the headers outside the header digest");
    let stated: BTreeSet<String> = stated
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|name| name.ends_with(".h") && *name != "bindings.h")
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        stated, outside,
        "the guide's set, and the headers the C sources under native/ reach outside the digest"
    );
}

/// Both digest scripts produce the recorded answers when the caller sets `BASH_ENV` and `CPATH`.
#[test]
fn the_build_script_reads_the_digest_scripts_answers_under_its_caller_s_environment() {
    let tree = Tree::new("build-script-environment");
    let root = &tree.0;
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "echo startup\n").unwrap();
    let decoy = root.join("decoy");
    std::fs::create_dir_all(decoy.join("spdk")).unwrap();
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    let script = build_script();
    let flags: Vec<&str> = env!("SPDK_SYS_PROBE_FLAGS").split('\x1f').collect();
    let target = flags
        .iter()
        .find_map(|flag| flag.strip_prefix("--target="))
        .unwrap();
    let rustflags: Vec<&str> = flags
        .iter()
        .copied()
        .filter(|flag| !flag.starts_with("--target="))
        .collect();
    let run = |variables: &[(&str, &Path)]| {
        let output = Command::new(&script)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
            .env("OUT_DIR", &out)
            .env("PROFILE", "debug")
            .env("TARGET", target)
            .env("HOST", target)
            .env("RUSTC", env!("SPDK_SYS_RUSTC"))
            .env("CARGO_ENCODED_RUSTFLAGS", rustflags.join("\x1f"))
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.success(), stderr)
    };
    let (plain, stderr) = run(&[]);
    assert!(
        plain,
        "the build script passes on this host's install: {stderr}"
    );
    // GCC searches `CPATH` ahead of its system directories and ahead of a `-I` that names one,
    // such as `/usr/local/include`. If GCC resolves either include through `CPATH`, the decoy's
    // `#error` fails the build.
    for header in ["stdint.h", "spdk/nvme.h"] {
        let poisoned = "#error \"CPATH reached the compiler\"\n";
        std::fs::write(decoy.join(header), poisoned).unwrap();
    }
    let (under, stderr) = run(&[("BASH_ENV", &startup), ("CPATH", &decoy)]);
    assert!(under, "{stderr}");
}

/// Copies this crate's `regenerate.sh` and each regular file directly under `native/` to the crate
/// directory `dir`.
fn crate_copy(dir: &Path) {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(dir.join("native")).unwrap();
    std::fs::copy(manifest.join("regenerate.sh"), dir.join("regenerate.sh")).unwrap();
    for entry in std::fs::read_dir(manifest.join("native")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), dir.join("native").join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn the_generator_and_output_digests_hash_their_own_files_under_a_cdpath() {
    let tree = Tree::new("digest-cdpath");
    let root = &tree.0;
    let (krate, decoy) = (root.join("crate"), root.join("decoy"));
    for (dir, text) in [(&krate, "own\n"), (&decoy, "other\n")] {
        crate_copy(dir);
        std::fs::write(dir.join("native/bindings.h"), text).unwrap();
        std::fs::create_dir(dir.join("out")).unwrap();
        for name in ["bindings.rs", "layout.inc", "layout_table.rs"] {
            std::fs::write(dir.join("out").join(name), text).unwrap();
        }
    }
    let rows: [(&[&str], usize); 2] = [
        (&["native/generator-digest.sh"], 64),
        (&["native/output-digest.sh", "out"], 16),
    ];
    for (words, digits) in rows {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let plain = printed(&krate, &words, None);
        assert!(one_digest(&plain, digits), "{words:?}: {plain:?}");
        assert_eq!(printed(&krate, &words, Some(&decoy)), plain, "{words:?}");
    }
}

/// The stand-ins derive their `--version` answers from the tool pins in `regenerate.sh`.
fn required(tool: &str) -> String {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("regenerate.sh");
    let text = std::fs::read_to_string(script).unwrap();
    let start = std::format!("require {tool} ");
    let line = text.lines().find(|line| line.starts_with(&start)).unwrap();
    line.rsplit('"').nth(1).unwrap().to_string()
}

/// `bindgen` writes its `--raw-line` words as the bindings file, so a changed raw line changes the
/// bindings' bytes.
fn regeneration_stubs(stub: &Path) {
    let version = |tool: &str| std::format!("echo '{}'", required(tool));
    executable(
        stub,
        "pkg-config",
        r#"include=$(cd "${0%/*}/../include" && pwd) || exit
case "$*" in
  --cflags*) echo "-I$include -include rte_config.h -mcpu=stand-in" ;;
  --variable=includedir*) echo "$include" ;;
  --static*) echo -lrte_eal ;;
esac
"#,
    );
    // The header digest starts the compiler under `PATH`, `HOME` and `TMPDIR` alone, and the reader
    // starts `pkg-config` under `PATH` and its two search paths alone, so each stand-in names the
    // headers by its own place beside `include`. The compiler lists the header the stand-in
    // flags force in and the one the bindings include, both under that include root.
    executable(
        stub,
        "cc",
        &std::format!(
            "{GCC}include=$(cd \"$(dirname \"$0\")/../include\" && pwd) || exit\necho \"x: \
             native/bindings.h $include/rte_config.h $include/own.h\"\n"
        ),
    );
    executable(
        stub,
        "clang",
        &std::format!(
            "case \" $* \" in *' --version '*) {} ;; esac\n\
             while [ $# -gt 1 ]; do [ \"$1\" != -o ] || : > \"$2\"; shift; done\n",
            version("clang")
        ),
    );
    executable(
        stub,
        "rustfmt",
        &std::format!("[ \"${{1:-}}\" != --version ] || {}\n", version("rustfmt")),
    );
    executable(
        stub,
        "rustc",
        r#"case "${@: -1}" in
  native/macro_closure.rs) body=': > "$2"' ;;
  native/layout_table.rs) body='{ echo layout; cat "$1"; } > "$2"; { echo table; cat "$1"; } > "$3"' ;;
esac
printf '#!/usr/bin/env bash\n%s\n' "$body" > "$4"
chmod +x "$4"
"#,
    );
    executable(
        stub,
        "bindgen",
        &std::format!(
            "[ \"${{1:-}}\" != --version ] || {{ {}; exit; }}\n{}",
            version("bindgen"),
            r#"lines=()
while [ $# -gt 0 ]; do
  case $1 in
    --output) output=$2 ;;
    --raw-line) lines+=("$2") ;;
  esac
  shift
done
printf '%s\n' "${lines[@]}" > "$output"
"#
        ),
    );
}

/// `linked_launcher` links the checkout's launcher at `top/scripts/tool.sh`, where a copy of the
/// crate under `top/crates/spdk-sys` starts it. The launcher resolves the link and builds the
/// tool of the checkout it stands in.
fn linked_launcher(top: &Path) {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    std::fs::create_dir_all(top.join("scripts")).unwrap();
    std::os::unix::fs::symlink(launcher, top.join("scripts/tool.sh")).unwrap();
}

/// `regenerate.sh` starts the tool's word `scratch` through the launcher beside each copy.
fn regeneration_tree(root: &Path, tops: &[&str]) -> PathBuf {
    let (stub, include) = (root.join("stub"), root.join("include"));
    std::fs::create_dir(&stub).unwrap();
    std::fs::create_dir(&include).unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    std::fs::write(include.join("rte_config.h"), "#define STAND_IN 1\n").unwrap();
    regeneration_stubs(&stub);
    for top in tops {
        crate_copy(&root.join(top).join("crates/spdk-sys"));
        linked_launcher(&root.join(top));
    }
    stub
}

/// The stand-in directory leads `PATH`, so `regenerate.sh` and the digest scripts start the stand-ins.
fn regenerating(top: &Path, stub: &Path, variables: &[(&str, &OsStr)]) -> Command {
    let inherited = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(stub.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .unwrap();
    let root = stub.parent().unwrap();
    // The stand-in directory holds a `cc` and a `rustc`, so the launcher's build stands first.
    warmed(root);
    let mut command = cleared(&path, root);
    command
        .arg("crates/spdk-sys/regenerate.sh")
        .current_dir(top)
        .envs(variables.iter().copied());
    command
}

fn regeneration(top: &Path, stub: &Path, variables: &[(&str, &OsStr)]) -> std::process::Output {
    regenerating(top, stub, variables).output().unwrap()
}

fn regenerated(top: &Path, stub: &Path, variables: &[(&str, &OsStr)]) -> String {
    let output = regeneration(top, stub, variables);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{variables:?}: {stderr}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_regeneration_refuses_a_digest_answer_of_another_form_before_it_names_a_path() {
    let tree = Tree::new("regenerate-answers");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    let upper = "A".repeat(64);
    for (name, answer, form) in [
        (
            "output-digest.sh",
            "../../elsewhere",
            "16 hexadecimal digits",
        ),
        ("output-digest.sh", "", "16 hexadecimal digits"),
        (
            "output-digest.sh",
            "0123456789abcdef0",
            "16 hexadecimal digits",
        ),
        ("header-digest.sh", "0123", "SHA-256 digest"),
        ("header-digest.sh", upper.as_str(), "SHA-256 digest"),
        ("generator-digest.sh", "x y", "SHA-256 digest"),
    ] {
        let script = krate.join("native").join(name);
        let original = std::fs::read(&script).unwrap();
        executable(
            &krate.join("native"),
            name,
            &std::format!("echo '{answer}'\n"),
        );
        let refused = regeneration(&own, &stub, &[]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let line =
            std::format!("regenerate.sh: native/{name} answered `{answer}`, which is no {form}");
        assert!(!refused.status.success(), "{name} {answer:?}: exit 0");
        assert!(stderr.contains(&line), "{name} {answer:?}: {stderr}");
        let written = generated(&krate);
        assert!(
            written.0.is_empty() && written.1.is_empty(),
            "{name} {answer:?}: {written:?}"
        );
        assert!(
            !krate.join("src/elsewhere").exists(),
            "{name} {answer:?}: the answer named a directory outside the outputs"
        );
        std::fs::write(&script, original).unwrap();
    }
    regenerated(&own, &stub, &[]);
    let (records, outputs) = generated(&krate);
    assert!(records.len() == 1 && outputs.len() == 1, "{records:?}");
}

/// An absent `installs` or `outputs` directory reads as empty, so a tree the run left untouched
/// compares as empty.
fn generated(krate: &Path) -> (BTreeMap<String, String>, BTreeSet<String>) {
    let names = |dir: &str| -> BTreeSet<String> {
        match std::fs::read_dir(krate.join("src/generated").join(dir)) {
            Ok(entries) => entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
            Err(error) => std::panic!("{dir} of {}: {error}", krate.display()),
        }
    };
    let records = names("installs")
        .into_iter()
        .map(|name| {
            let record = krate.join("src/generated/installs").join(&name);
            let text = std::fs::read_to_string(record).unwrap();
            (name, text)
        })
        .collect();
    (records, names("outputs"))
}

/// Puts a `pkg-config` ahead of the regeneration's stand-in in `stub`, which stays beside it as
/// `pkg-config-of-the-install`: it runs the shell text `body` for the query `query`, where
/// `"$real" "$@"` starts the stand-in on the query, and hands every other query to the stand-in.
fn regeneration_answering(stub: &Path, query: &str, body: &str) {
    let real = stub.join("pkg-config-of-the-install");
    if !real.exists() {
        std::fs::rename(stub.join("pkg-config"), &real).unwrap();
    }
    let text = std::format!(
        "real=$0-of-the-install\nif [ \"$*\" = '{query}' ]; then\n{body}\nfi\nexec \"$real\" \"$@\"\n"
    );
    executable(stub, "pkg-config", &text);
}

/// The regeneration asks `pkg-config` through the tool's word `answer`, which holds each answer to
/// the reader's table, and stops at the word's exit status. A query that prints its line and then
/// exits 1 gives a reader of a here-string, which keeps no exit status, that line as the
/// install's flags, and a tab between two flags parts them for a reader of every blank. The
/// regeneration stops at each of its three queries that fails behind its line, and at flags that
/// hold a tab, with the word's line, which names the query and the row, and writes no record and
/// no output. With the stand-in as it stands the same tree regenerates.
#[test]
fn the_regeneration_stops_at_a_query_that_failed_behind_its_line_and_at_flags_outside_the_table() {
    const FLAGS: &str = "--cflags libdpdk spdk_nvme spdk_env_dpdk";
    let tree = Tree::new("regenerate-answers-table");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    let failed = r#""$real" "$@"; exit 1"#;
    let tabbed = r#"printf -- '-I/x/include\t-mcpu=stand-in\n'; exit"#;
    for (query, body, held, table) in [
        (FLAGS, failed, "ended with status 1 ", "A1"),
        (
            "--variable=includedir libdpdk",
            failed,
            "ended with status 1 ",
            "A1",
        ),
        (
            "--static --libs libdpdk",
            failed,
            "ended with status 1 ",
            "A1",
        ),
        (FLAGS, tabbed, "answered the byte 0x09 at offset 12, ", "A4"),
    ] {
        regeneration_answering(&stub, query, body);
        let refused = regeneration(&own, &stub, &[]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let line = std::format!("native-install: pkg-config {query} {held}");
        assert_eq!(refused.status.code(), Some(1), "{query}: {stderr}");
        assert!(
            stderr.contains(&line) && stderr.contains(&row(table)),
            "{query}: {stderr}"
        );
        let written = generated(&krate);
        assert!(
            written.0.is_empty() && written.1.is_empty(),
            "{query}: {written:?}"
        );
    }
    regeneration_answering(&stub, "no query", "exit");
    regenerated(&own, &stub, &[]);
    let (records, outputs) = generated(&krate);
    assert!(records.len() == 1 && outputs.len() == 1, "{records:?}");
}

/// The regeneration takes `SPDK_PKG_CONFIG_PATH` by the build's rule: absent, it asks over the
/// default `/usr/local/lib/pkgconfig`; an empty value and a value with an entry that is no
/// absolute path, an empty entry among them, are refused by the variable's name ahead of any
/// query, where the build refuses them, and no record and no output is written. The stand-in
/// writes the two search paths of each of its starts beside itself: none stands behind a
/// refusal, and behind a run each of the three queries was asked over the default, or over the
/// value as it stands.
#[test]
fn the_regeneration_takes_the_metadata_path_variable_by_the_build_s_rule() {
    let tree = Tree::new("regenerate-metadata-path");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    let asked = stub.join("asked");
    std::fs::rename(
        stub.join("pkg-config"),
        stub.join("pkg-config-of-the-install"),
    )
    .unwrap();
    let noting = "printf '%s %s\\n' \"$PKG_CONFIG_PATH\" \"$PKG_CONFIG_LIBDIR\" >> \
                  \"${0%/*}/asked\"\nexec \"$0-of-the-install\" \"$@\"\n";
    executable(&stub, "pkg-config", noting);
    for value in ["", "relative/pkgconfig", "/a:relative", "/a::/b"] {
        let variables = [("SPDK_PKG_CONFIG_PATH", OsStr::new(value))];
        let refused = regeneration(&own, &stub, &variables);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let line = std::format!("regenerate.sh: SPDK_PKG_CONFIG_PATH is `{value}`");
        assert_eq!(refused.status.code(), Some(1), "{value:?}: {stderr}");
        assert!(stderr.contains(&line), "{value:?}: {stderr}");
        assert!(
            !asked.exists(),
            "{value:?}: the regeneration asked pkg-config"
        );
        let written = generated(&krate);
        assert!(
            written.0.is_empty() && written.1.is_empty(),
            "{value:?}: {written:?}"
        );
    }
    for (value, over) in [
        (None, "/usr/local/lib/pkgconfig"),
        (Some("/x/pkgconfig:/y"), "/x/pkgconfig:/y"),
    ] {
        let variable = value.map(|value| ("SPDK_PKG_CONFIG_PATH", OsStr::new(value)));
        regenerated(&own, &stub, variable.as_slice());
        let starts = std::fs::read_to_string(&asked).unwrap();
        assert_eq!(
            starts,
            std::format!("{over} {over}\n").repeat(3),
            "{value:?}"
        );
        std::fs::remove_file(&asked).unwrap();
    }
}

/// Under an inherited `nocasematch` a pattern of the shell matches without regard to case, and a
/// library `-lASAN` of libdpdk would read as the sanitizer's `-lasan`. The regeneration turns the
/// option off at its start: under a start-up file that sets it, an install whose libdpdk links
/// `-lASAN`, or `-lasan2`, a library whose name opens with the sanitizer's, or `-lvendor-lasan`,
/// one whose name ends in it, gives the record of an ordinary install, and one that links
/// `-lasan`, last or ahead of another library, the record of a sanitized install, so the
/// libraries' words are read whole and by their bytes, in any place of the answer.
#[test]
fn the_regeneration_reads_libdpdk_s_libraries_by_their_bytes_under_an_inherited_nocasematch() {
    let tree = Tree::new("regenerate-nocasematch");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "shopt -s nocasematch\n").unwrap();
    let ordinary = std::format!("{}-unknown-linux-gnu-stand-in", std::env::consts::ARCH);
    for (library, name, sanitizer) in [
        ("-lASAN", ordinary.clone(), ""),
        ("-lasan2", ordinary.clone(), ""),
        ("-lvendor-lasan", ordinary.clone(), ""),
        (
            "-lasan",
            std::format!("{ordinary}-asan"),
            " Sanitizer: address.",
        ),
        (
            "-lasan -lm",
            std::format!("{ordinary}-asan"),
            " Sanitizer: address.",
        ),
    ] {
        let libraries = std::format!("echo '-lrte_eal {library}'; exit");
        regeneration_answering(&stub, "--static --libs libdpdk", &libraries);
        regenerated(&own, &stub, &[("BASH_ENV", startup.as_os_str())]);
        let (records, _) = generated(&krate);
        let target = std::format!(
            "Target: {}-unknown-linux-gnu.{sanitizer} Flags: ",
            std::env::consts::ARCH
        );
        let record = records.get(&name);
        assert!(
            record.is_some_and(|text| text.starts_with(&target)),
            "{library}: {records:?}"
        );
        std::fs::remove_file(krate.join("src/generated/installs").join(&name)).unwrap();
    }
}

/// The regeneration joins the install's flags into the record's target line, and Bash joins by
/// the first byte of `IFS`. A start-up file can set that variable in the script's shell, where
/// one of the environment is reset; the file of this case sets it where `$0` names the
/// regeneration alone, since each stand-in is a Bash script that reads `BASH_ENV` too. The
/// script unsets `IFS` at its start: under a line feed and a tab, a tab, a comma and the empty
/// value, each run leaves the record and the output of a plain run. A script that joined by the
/// inherited value wrote a target line over several lines, or one parted by tabs, by commas or
/// by nothing, at status 0, which no build selects.
#[test]
fn the_regeneration_joins_the_flags_of_a_target_line_by_single_spaces_under_an_inherited_ifs() {
    let tree = Tree::new("regenerate-ifs");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let plain = generated(&krate);
    let (records, outputs) = &plain;
    assert!(records.len() == 1 && outputs.len() == 1, "{plain:?}");
    let target = std::format!(
        "Target: {}-unknown-linux-gnu. Flags: -I{} -include rte_config.h -mcpu=stand-in -Inative\n",
        std::env::consts::ARCH,
        root.join("include").display()
    );
    let record = records.values().next().unwrap();
    assert!(record.starts_with(&target), "{record}");
    let startup = root.join("startup.sh");
    for ifs in ["$'\\n\\t'", "$'\\t'", ",", ""] {
        let sets = std::format!("[[ $0 != */regenerate.sh ]] || IFS={ifs}\n");
        std::fs::write(&startup, sets).unwrap();
        regenerated(&own, &stub, &[("BASH_ENV", startup.as_os_str())]);
        assert_eq!(generated(&krate), plain, "IFS={ifs}");
    }
}

/// A start-up file can leave a name reference on a name the regeneration assigns or unsets, and
/// an assignment or an `unset` through a reference reaches the name it points at. Under
/// `declare -n roots=core` the count of the include root's flags landed in `core`, and the
/// script wrote a second record, named for the core `1`, with the first one's target line, so
/// the build found two; under `declare -n IFS=SPDK_PKG_CONFIG_PATH` its `unset IFS` dropped the
/// metadata path its caller asked over, and it asked over the default install. The script
/// clears each name it assigns or unsets of a reference ahead of its first use: under either
/// file a run leaves the record and the output of a plain run and asks each of its three
/// queries over the caller's path. The file of this case declares the reference where `$0`
/// names the regeneration alone, as the case of the inherited `IFS` does.
#[test]
fn the_regeneration_clears_a_name_reference_that_a_start_up_file_left_on_a_name_it_uses() {
    let tree = Tree::new("regenerate-name-reference");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    let asked = stub.join("asked");
    std::fs::rename(
        stub.join("pkg-config"),
        stub.join("pkg-config-of-the-install"),
    )
    .unwrap();
    let noting = "printf '%s %s\\n' \"$PKG_CONFIG_PATH\" \"$PKG_CONFIG_LIBDIR\" >> \
                  \"${0%/*}/asked\"\nexec \"$0-of-the-install\" \"$@\"\n";
    executable(&stub, "pkg-config", noting);
    let path = ("SPDK_PKG_CONFIG_PATH", OsStr::new("/x/pkgconfig"));
    let over = "/x/pkgconfig /x/pkgconfig\n".repeat(3);
    regenerated(&own, &stub, &[path]);
    let plain = generated(&krate);
    let (records, outputs) = &plain;
    assert!(records.len() == 1 && outputs.len() == 1, "{plain:?}");
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), over);
    let startup = root.join("startup.sh");
    for declared in ["roots=core", "IFS=SPDK_PKG_CONFIG_PATH"] {
        std::fs::remove_file(&asked).unwrap();
        let sets = std::format!("[[ $0 != */regenerate.sh ]] || declare -n {declared}\n");
        std::fs::write(&startup, sets).unwrap();
        regenerated(&own, &stub, &[path, ("BASH_ENV", startup.as_os_str())]);
        assert_eq!(generated(&krate), plain, "{declared}");
        assert_eq!(std::fs::read_to_string(&asked).unwrap(), over, "{declared}");
    }
}

/// The include root's flag stands first among the install's flags and once, as the build, the
/// install script's `record` and the lane hold it. A `pkg-config` that answers the flags with
/// the root's flag a second time behind a valid first flag and core ends the regeneration at
/// that count, with the record and the output of the run ahead as they were; a script that
/// held the first flag alone wrote a record that each of the three refuses. With the stand-in
/// as it stands the same tree regenerates to the same record.
#[test]
fn the_regeneration_stops_at_flags_that_name_the_include_root_twice() {
    let tree = Tree::new("regenerate-root-twice");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let plain = generated(&krate);
    let twice = "include=$(cd \"${0%/*}/../include\" && pwd) || exit\n\
                 echo \"-I$include -include rte_config.h -mcpu=stand-in -I$include\"; exit";
    regeneration_answering(&stub, "--cflags libdpdk spdk_nvme spdk_env_dpdk", twice);
    let refused = regeneration(&own, &stub, &[]);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let line = std::format!(
        "regenerate.sh: the install's flags name its include root -I{} 2 times\n",
        root.join("include").display()
    );
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(stderr.ends_with(&line), "{stderr}");
    assert_eq!(generated(&krate), plain);
    regeneration_answering(&stub, "no query", "exit");
    regenerated(&own, &stub, &[]);
    assert_eq!(generated(&krate), plain);
}

/// `own` and `decoy` hold the same relative paths, which makes directory selection through `CDPATH`
/// observable in where the record and the output land.
#[test]
fn the_regeneration_writes_its_own_checkout_under_a_cdpath() {
    let tree = Tree::new("regenerate-cdpath");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own", "decoy"]);
    let (own, decoy) = (root.join("own"), root.join("decoy"));
    let stdout = regenerated(&own, &stub, &[("CDPATH", decoy.as_os_str())]);
    assert!(
        !stdout.contains(&*decoy.to_string_lossy()),
        "the regeneration printed a directory of CDPATH: {stdout}"
    );
    let (records, outputs) = generated(&own.join("crates/spdk-sys"));
    assert!(
        records.len() == 1 && outputs.len() == 1,
        "the regeneration writes one record and one output into its own checkout: \
         {records:?} {outputs:?}"
    );
    assert!(
        !decoy.join("crates/spdk-sys/src").exists(),
        "the regeneration wrote into the checkout on CDPATH"
    );
}

/// A noninteractive Bash runs the file `BASH_ENV` names ahead of its script, so text that file prints
/// under a digest script precedes the script's digest line, and text it prints under the tool's
/// launcher precedes a word's answer.
#[test]
fn the_regeneration_records_each_digest_script_s_answer_under_a_bash_env_that_prints() {
    let tree = Tree::new("regenerate-bash-env");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let plain = generated(&krate);
    let (records, outputs) = &plain;
    assert!(records.len() == 1 && outputs.len() == 1, "{plain:?}");
    let lines: Vec<&str> = records.values().next().unwrap().lines().collect();
    let output = outputs.first().unwrap();
    assert!(
        lines.len() == 3
            && lines[1]
                .strip_prefix("Header digest: ")
                .is_some_and(|digest| one_digest(&std::format!("{digest}\n"), 64))
            && lines[2].strip_prefix("Output: ") == Some(output)
            && one_digest(&std::format!("{output}\n"), 16),
        "{plain:?}"
    );
    let bindings = krate.join("src/generated/outputs").join(output);
    let bindings = std::fs::read_to_string(bindings.join("bindings.rs")).unwrap();
    let generator = printed(&krate, &[OsStr::new("native/generator-digest.sh")], None);
    let recorded = std::format!("// Generator digest: {generator}");
    assert!(
        one_digest(&generator, 64) && bindings.contains(&recorded),
        "{bindings}"
    );
    let startup = root.join("startup.sh");
    for name in [
        "native/header-digest.sh",
        "native/generator-digest.sh",
        "native/output-digest.sh",
        "../../scripts/tool.sh",
    ] {
        // Each stand-in is a Bash script that reads `BASH_ENV` too, so the file prints where `$0` names
        // the row's script: one of the three digest scripts, or the launcher of the tool's words.
        let prints = std::format!("[[ $0 != {name} ]] || echo startup\n");
        std::fs::write(&startup, prints).unwrap();
        regenerated(&own, &stub, &[("BASH_ENV", startup.as_os_str())]);
        assert_eq!(generated(&krate), plain, "{name}");
    }
}

/// A noninteractive Bash runs the file `BASH_ENV` names ahead of its script, and `build` reads the
/// launcher's standard output as the tool's answer.
#[test]
fn the_build_reads_the_tool_s_answers_under_a_bash_env_that_prints() {
    let (options, flags, drivers) = documented_recipe();
    let tree = Tree::new("install-bash-env");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let startup = root.join("startup.sh");
    // The stand-ins are Bash scripts as well, so the file prints under the launcher alone.
    std::fs::write(&startup, "[[ $0 != */scripts/tool.sh ]] || echo startup\n").unwrap();
    let dir = root.join("case");
    std::fs::create_dir(&dir).unwrap();
    let start = Start {
        variables: &[("BASH_ENV", startup.as_os_str())],
        ..Start::plain()
    };
    let neoverse_v3 = Some(&b"0x00000000410fd841\n"[..]);
    let built = built_as(root, &dir, &dir.join("prefix"), neoverse_v3, &start);
    if unlisted(root, &built.stderr) {
        return;
    }
    let configure: Vec<String> = options
        .iter()
        .cloned()
        .chain([std::format!("--prefix={}", built.prefix.display())])
        .collect();
    assert_eq!(
        built.configure.as_ref(),
        Some(&configure),
        "{}",
        built.stderr
    );
    let make = [
        "-j1".to_string(),
        std::format!("{flags} -Dplatform=v2"),
        drivers,
    ];
    assert_eq!(built.make.as_deref(), Some(&make[..]), "{}", built.stderr);
}

/// `mktemp -d` spells the build tree under `TMPDIR` as the caller wrote it, and a compiler names
/// the directory it runs in by its resolved path. The prefix map covers both the spelled and
/// resolved build-tree paths.
#[test]
fn the_build_maps_its_tree_as_spelled_and_as_resolved_under_a_linked_scratch() {
    let tree = Tree::new("install-linked-scratch");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let link = root.join("link");
    std::os::unix::fs::symlink(root, &link).unwrap();
    let dir = root.join("case");
    std::fs::create_dir(&dir).unwrap();
    let start = Start {
        variables: &[("TMPDIR", link.as_os_str())],
        ..Start::plain()
    };
    let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
    if unlisted(root, &built.stderr) {
        return;
    }
    let [spelled, resolved] = &built.trees[..] else {
        std::panic!("the map names {:?}: {}", built.trees, built.stderr);
    };
    assert_eq!(spelled.parent(), Some(link.as_path()));
    assert_eq!(resolved.parent(), Some(root.as_path()));
    assert_eq!(spelled.file_name(), resolved.file_name());
    let inputs = built.inputs.unwrap_or_default();
    assert!(inputs.ends_with(MAP_LINE), "{inputs}");
    assert!(!inputs.contains("tmp."), "{inputs}");
}

/// `build` enforces the prefix map's path restrictions before cloning: it rejects build-tree
/// paths containing `=` or a space.
#[test]
fn the_build_refuses_a_tree_whose_name_the_prefix_map_cannot_carry() {
    let tree = Tree::new("install-unlisted-scratch");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    for name in ["a=b", "a b"] {
        let scratch = root.join(name);
        std::fs::create_dir(&scratch).unwrap();
        let dir = scratch.join("case");
        std::fs::create_dir(&dir).unwrap();
        let prefix = root.join(std::format!("prefix-{}", name.len()));
        std::fs::create_dir_all(&prefix).unwrap();
        let start = Start {
            variables: &[("TMPDIR", scratch.as_os_str())],
            ..Start::plain()
        };
        let built = built_as(root, &dir, &prefix, None, &start);
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(!built.success, "{name}: the build exited 0");
        assert!(!built.cloned, "{name}: the refused build cloned");
        let refusal = std::format!("install.sh: the build tree {}/tmp.", scratch.display());
        assert!(built.stderr.contains(&refusal), "{name}: {}", built.stderr);
        assert!(
            built.stderr.contains("holds a byte outside "),
            "{name}: {}",
            built.stderr
        );
        assert_eq!(entries(&scratch), [OsString::from("case")], "{name}");
    }
}

/// The copy of the install script stands two levels below a stand-in launcher, which answers a
/// word with the bytes of the file of that name under `REPLIES` at exit 0.
fn under_a_stand_in_launcher(root: &Path) -> PathBuf {
    let native = root.join("checkout/crates/spdk-sys/native");
    std::fs::create_dir_all(&native).unwrap();
    std::fs::copy(script(), native.join("install.sh")).unwrap();
    std::fs::create_dir(root.join("checkout/scripts")).unwrap();
    executable(
        &root.join("checkout/scripts"),
        "tool.sh",
        "cat \"$REPLIES/$2\"\n",
    );
    native.join("install.sh")
}

/// The tool prints one absolute path of its listed bytes for PREFIX with the judged directory's
/// device and inode on a second line, and nothing or one implementer and part for the register.
/// `build` hands the path to `configure`, compares the numbers with the directory it copies into
/// and compares the pair with its pin, so an answer of another form at exit 0 stops it before the
/// clone.
#[test]
fn the_build_refuses_an_answer_of_another_form_than_the_tool_prints_before_it_clones() {
    let tree = Tree::new("install-answers");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    let copy = under_a_stand_in_launcher(root);
    let replies = root.join("replies");
    std::fs::create_dir(&replies).unwrap();
    // The stand-in launcher answers for a path of listed bytes, whatever bytes the scratch root holds.
    let prefix = Path::new("/kestrike-stand-in/prefix");
    let path = std::format!("{}\nparent 2049 131\n", prefix.display());
    // `build` reads the compiler's version through `cleared`, starts `scratch` ahead of its tree and
    // `lookups` ahead of its clone, behind the two answers this case varies.
    std::fs::write(replies.join("cleared"), "stand-in cc 1.0\n").unwrap();
    std::fs::write(replies.join("scratch"), "").unwrap();
    std::fs::write(replies.join("lookups"), "").unwrap();
    let answered = |path: &str, part: &str| {
        std::fs::write(replies.join("prefix"), path).unwrap();
        std::fs::write(replies.join("arm-part"), part).unwrap();
        let output = bash(&stub)
            .arg(&copy)
            .arg("build")
            .arg(prefix)
            .env("REPLIES", &replies)
            .output()
            .unwrap();
        let words = read_if_present(&called);
        if words.is_some() {
            std::fs::remove_file(&called).unwrap();
        }
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success(), "{path:?} {part:?}: {stderr}");
        (words, stderr)
    };
    for part in ["", "0x41 0xd84\n", "0x41 0xd4f\n"] {
        let (words, stderr) = answered(&path, part);
        let words = words.unwrap_or_default();
        assert!(
            words.starts_with("clone ") && words.lines().count() == 1,
            "{part:?}: git was called with {words:?}: {stderr}"
        );
    }
    let two = std::format!("{path}{path}");
    let spaced = std::format!("{} x\nparent 2049 131\n", prefix.display());
    let judged = |line: &str| std::format!("{}\n{line}\n", prefix.display());
    let (alone, third) = (
        std::format!("{}\n", prefix.display()),
        judged("parent 2049 131\nx"),
    );
    let (unnamed, entry) = (judged("2049 131"), judged("entry 2049 131"));
    let (short, signed, hexadecimal) = (
        judged("directory 2049"),
        judged("directory -2049 131"),
        judged("directory 0x801 131"),
    );
    let unresolved = [
        "/kestrike-stand-in/../prefix",
        "/kestrike-stand-in/./prefix",
        "/kestrike-stand-in//prefix",
        "/kestrike-stand-in/prefix/",
        "/..",
        "/",
    ]
    .map(|path| std::format!("{path}\nparent 2049 131\n"));
    let unresolved = unresolved.iter().map(|path| (path.as_str(), "", "prefix"));
    let malformed = [
        ("", "", "prefix"),
        ("relative/prefix\nparent 2049 131\n", "", "prefix"),
        (spaced.as_str(), "", "prefix"),
        (two.as_str(), "", "prefix"),
        (alone.as_str(), "", "prefix"),
        (third.as_str(), "", "prefix"),
        (unnamed.as_str(), "", "prefix"),
        (entry.as_str(), "", "prefix"),
        (short.as_str(), "", "prefix"),
        (signed.as_str(), "", "prefix"),
        (hexadecimal.as_str(), "", "prefix"),
        (path.as_str(), "0x41\n", "arm-part"),
        (path.as_str(), "0x41 0xD84\n", "arm-part"),
        (path.as_str(), "0x41 0xd84 x\n", "arm-part"),
        (path.as_str(), "startup\n0x41 0xd84\n", "arm-part"),
    ];
    for (path, part, word) in malformed.into_iter().chain(unresolved) {
        let (words, stderr) = answered(path, part);
        assert_eq!(
            words, None,
            "{path:?} {part:?}: the refused build called git"
        );
        let line = std::format!("install.sh: native-install {word} answered ");
        assert!(stderr.contains(&line), "{path:?} {part:?}: {stderr}");
    }
    // A launcher that answers the word `lookups` with nothing at exit 1, as a tool that started
    // no probe does: the build names probes that did not run and calls no git. A build that
    // read every exit 1 of the word as a host that lacks a lookup prints a line of no name.
    std::fs::remove_file(replies.join("lookups")).unwrap();
    let (words, stderr) = answered(&path, "");
    assert_eq!(words, None, "the build called git: {stderr}");
    let line = "install.sh: the probes of what the build host holds of DPDK's lookups did not \
                run (exit 1)\n";
    assert!(stderr.contains(line), "{stderr}");
}

/// Tests that rebind `MIDR_EL1` source the script and call `build` directly. `install.sh build`
/// starts `prefix` with PREFIX, then `arm-part` once, with cpu0's register file, and reaches
/// `git clone` after both answers.
#[test]
fn the_build_word_judges_its_prefix_and_the_register_of_cpu0_ahead_of_its_clone() {
    let tree = Tree::new("install-build-word");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, "", "");
    let copy = under_a_stand_in_launcher(root);
    executable(
        &root.join("checkout/scripts"),
        "tool.sh",
        "printf '%s\\n' \"$*\" >> \"$REPLIES/started\"\ncat \"$REPLIES/$2\"\n",
    );
    let prefix = "/kestrike-stand-in/prefix";
    let judged = [
        "native-install prefix /kestrike-stand-in/prefix",
        "native-install arm-part /sys/devices/system/cpu/cpu0/regs/identification/midr_el1",
    ];
    for (case, part, platform) in [
        ("no-part", "", ""),
        ("neoverse-v3", "0x41 0xd84\n", " -Dplatform=v2"),
    ] {
        let replies = root.join(case);
        std::fs::create_dir(&replies).unwrap();
        for (word, answer) in [
            ("prefix", std::format!("{prefix}\nparent 2049 131\n")),
            ("arm-part", part.to_string()),
            ("cleared", "stand-in cc 1.0\n".to_string()),
            ("scratch", String::new()),
            ("lookups", String::new()),
            ("apply", String::new()),
        ] {
            std::fs::write(replies.join(word), answer).unwrap();
        }
        let output = bash(&stub)
            .arg(&copy)
            .args(["build", prefix, "--enable-asan"])
            .env("REPLIES", &replies)
            .env("STUB_WORDS", &replies)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{case}: {stderr}");
        let started = read_if_present(&replies.join("started")).unwrap_or_default();
        let started: Vec<&str> = started.lines().collect();
        assert_eq!(started.get(..2), Some(&judged[..]), "{case}: {stderr}");
        let lookups: Vec<&str> = started
            .iter()
            .filter(|line| line.split(' ').nth(1) == Some("arm-part"))
            .copied()
            .collect();
        assert_eq!(
            lookups,
            [judged[1]],
            "{case}: the build starts one register lookup, of cpu0's file: {stderr}"
        );
        // One start of the word `lookups`, with the script's three lists in the word's order and
        // a file of a directory of the build's scratch tree for the link probe.
        let probes: Vec<&str> = started
            .iter()
            .filter(|line| line.split(' ').nth(1) == Some("lookups"))
            .copied()
            .collect();
        let lists = " numaif.h execinfo.h linux/userfaultfd.h --libraries numa --packages openssl";
        let file = match probes.as_slice() {
            [line] => line
                .strip_suffix(lists)
                .and_then(|words| words.strip_prefix("native-install lookups ")),
            _ => None,
        };
        assert!(
            file.is_some_and(|file| file.starts_with('/') && file.ends_with("/probes/probe")),
            "{case}: the build starts its probes once, over its lists: {probes:?}"
        );
        let words = read_if_present(&replies.join("git")).unwrap_or_default();
        assert!(
            words.starts_with("clone "),
            "{case}: git was called with {words:?}: {stderr}"
        );
        let make = std::format!(
            "native-install cleared -- make -j1 DPDKBUILD_FLAGS=-Denable_driver_sdk=true{platform} \
             DPDK_DRIVERS="
        );
        let made: Vec<&str> = started
            .iter()
            .filter(|line| line.starts_with("native-install cleared -- make -j"))
            .copied()
            .collect();
        assert!(
            made.len() == 1 && made[0].starts_with(&make),
            "{case}: behind the clone the build starts one make, with {make:?}: {started:?}"
        );
        std::fs::remove_file(stub.join("cloned")).unwrap();
    }
}

/// The installed headers hold the prefix `configure` gets, and a record's header digest follows
/// it. A PREFIX of plain names reaches `configure` as spelled, through a link at its last name or
/// at its parent, and a spelling with an empty component, `.` or `..` reaches it as the tool
/// resolves it.
#[test]
fn the_build_configures_a_prefix_of_plain_names_as_spelled_and_every_other_as_resolved() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("install-spelled");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    for (case, spelled, resolved, as_spelled) in [
        ("a-link", "link", "target", true),
        ("a-linked-parent", "link/absent", "target/absent", true),
        ("a-trailing-slash", "link/", "target", false),
        ("a-repeated-slash", "link//absent", "target/absent", false),
        ("a-dot", "link/./absent", "target/absent", false),
        ("a-dot-dot", "link/../link/absent", "target/absent", false),
        (
            "a-dot-dot-behind-a-link",
            "deep/../absent",
            "target/absent",
            false,
        ),
        ("a-plain-path-with-a-slash", "target/", "target", false),
    ] {
        let dir = root.join(case);
        std::fs::create_dir_all(dir.join("target")).unwrap();
        symlink("target", dir.join("link")).unwrap();
        if spelled.starts_with("deep/") {
            std::fs::create_dir(dir.join("target/sub")).unwrap();
            symlink("target/sub", dir.join("deep")).unwrap();
        }
        let (resolved, spelled) = (
            dir.join(resolved),
            std::format!("{}/{spelled}", dir.display()),
        );
        let built = built_at(root, &dir, Path::new(&spelled), None);
        if unlisted(root, &built.stderr) {
            return;
        }
        let configured = match as_spelled {
            true => spelled.clone(),
            false => resolved.display().to_string(),
        };
        let option = std::format!("--prefix={configured}");
        let configure = built.configure.unwrap_or_default();
        assert_eq!(configure.last(), Some(&option), "{case}: {}", built.stderr);
        let inputs = read_if_present(&resolved.join("share/spdk-sys/build-inputs.txt"));
        let inputs = inputs.unwrap_or_default();
        let named = std::format!("prefix {spelled} resolves to {}\n", resolved.display());
        assert!(
            inputs.contains(&std::format!("configure {option}\n")) && inputs.ends_with(&named),
            "{case}: {inputs}"
        );
    }
}

/// The stand-in `configure` keeps its `--prefix` and, as SPDK's does, a `DESTDIR` of its
/// environment. Each stand-in lists the exported variables it starts under.
const HONORING_CONFIGURE: &str = "printf '%s\\n' \"$@\" > \"$TMPDIR/words/configure\"\n\
    for word; do case $word in --prefix=*) printf %s \"${word#--prefix=}\" > \"$TMPDIR/words/configured\" ;; esac; done\n\
    [ -z \"${DESTDIR-}\" ] || printf %s \"$DESTDIR\" > \"$TMPDIR/words/kept\"\n\
    compgen -e >> \"$TMPDIR/words/reached\"\n";

/// The stand-in `make install` writes one archive where the makefiles of the pinned SPDK would:
/// under the `DESTDIR` of its command line, of its environment or of `configure`'s, in `libdir`,
/// `CONFIG_LIBDIR` or the `lib` of `CONFIG_PREFIX`, each read from the environment ahead of the
/// configured prefix, with a `libdir` of `MAKEFLAGS` ahead of all. Any other call runs the file
/// `during` of the case's directory where the case wrote one.
const HONORING_MAKE: &str = "compgen -e >> \"$TMPDIR/words/reached\"\n\
    [ \"${1:-}\" = install ] || { [ ! -f \"$TMPDIR/words/during\" ] || . \"$TMPDIR/words/during\"; exit; }\n\
    for word; do case $word in DESTDIR=*) stage=${word#DESTDIR=} ;; esac; done\n\
    for word in ${MAKEFLAGS-}; do case $word in libdir=*) libdir=${word#libdir=} ;; esac; done\n\
    base=${CONFIG_PREFIX-$(cat \"$TMPDIR/words/configured\")}\n\
    kept=$(cat \"$TMPDIR/words/kept\" 2>/dev/null) || true\n\
    into=${stage-${DESTDIR-$kept}}${libdir-${CONFIG_LIBDIR-$base/lib}}\n\
    mkdir -p \"$into\" && : > \"$into/libspdk_stub.a\"\n";

/// The variables a Bash stand-in sets for itself under an empty environment.
const SHELL_SET: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];

fn kept_variables() -> BTreeSet<String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike-tools/src/tools/native_install/cleared.rs");
    let text = std::fs::read_to_string(&source).unwrap();
    let (_, rest) = text.split_once("pub const KEPT: [&str; 6] = [").unwrap();
    let (names, _) = rest.split_once("];").unwrap();
    names
        .split(',')
        .map(|name| name.trim().trim_matches('"').to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

fn entries(directory: &Path) -> Vec<OsString> {
    let mut names: Vec<OsString> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

/// `mktemp -d` uses the `tmp.` prefix by default.
fn scratch_left(root: &Path) -> Vec<OsString> {
    let made = |name: &OsString| name.to_string_lossy().starts_with("tmp.");
    entries(root).into_iter().filter(made).collect()
}

/// The tool judges the directory PREFIX names ahead of the clone and prints its device and inode.
/// Where a link of PREFIX names another directory by the time of the install, the build stops
/// with both directories as they stood: `make install` writes to a stage of the build's own tree,
/// and the copy runs from the judged directory once PREFIX still names it.
#[test]
fn the_build_installs_nothing_where_a_link_of_its_prefix_changed_before_or_during_the_install() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("install-moved");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let retarget = "ln -sfn other \"$TMPDIR/words/link\"\n";
    let during = std::format!(
        "{HONORING_MAKE}[ \"${{1:-}}\" != install ] || {{ [ ! -f \"$TMPDIR/words/at-install\" ] || {retarget} }}\n"
    );
    build_stubs(&stub, HONORING_CONFIGURE, &during);
    for (case, file) in [("before", "during"), ("at", "at-install")] {
        let dir = root.join(case);
        for name in ["judged", "other"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        symlink("judged", dir.join("link")).unwrap();
        std::fs::write(dir.join(file), retarget).unwrap();
        let built = built_at(root, &dir, &dir.join("link"), None);
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(!built.success, "{case}: the build exited 0");
        let judged = dir.join("judged");
        let line = std::format!(
            "install.sh: {} no longer names {}, the directory the build judged before its clone",
            dir.join("link").display(),
            judged.display()
        );
        assert!(built.stderr.contains(&line), "{case}: {}", built.stderr);
        assert_eq!(built.inputs, None, "{case}: the build recorded its inputs");
        for name in ["judged", "other"] {
            let held = entries(&dir.join(name));
            assert!(held.is_empty(), "{case}: {name} holds {held:?}");
        }
    }
}

/// The comparison behind the tool's answer is with the device and inode the tool printed. A
/// directory that took the judged directory's name during the build has that name under both
/// spellings of PREFIX, and an entry made in the judged directory was never judged.
#[test]
fn the_build_installs_nothing_where_another_directory_took_the_judged_name() {
    let tree = Tree::new("install-replaced");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let swap = "cd \"$TMPDIR/words\" && mv judged aside && mkdir judged\n";
    let rows = [
        (
            "a-directory",
            "judged",
            swap,
            "judged is no longer the directory the build judged before its clone",
        ),
        (
            "a-parent",
            "judged/absent",
            swap,
            "judged/ is no longer the directory the build judged before its clone",
        ),
        (
            "an-entry",
            "judged",
            ": > \"$TMPDIR/words/judged/stale\"\n",
            "judged holds an entry made after the build judged it empty",
        ),
        (
            "a-taken-name",
            "judged/absent",
            "mkdir \"$TMPDIR/words/judged/absent\"\n",
            "judged/absent named no entry before the clone, and the build cannot make it",
        ),
    ];
    for (case, spelled, during, reason) in rows {
        let dir = root.join(case);
        std::fs::create_dir_all(dir.join("judged")).unwrap();
        std::fs::write(dir.join("during"), during).unwrap();
        let built = built_at(root, &dir, &dir.join(spelled), None);
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(!built.success, "{case}: the build exited 0");
        let line = std::format!("install.sh: {}/{reason}", dir.display());
        assert!(built.stderr.contains(&line), "{case}: {}", built.stderr);
        assert_eq!(built.inputs, None, "{case}: the build recorded its inputs");
        let held: Vec<OsString> = entries(&dir.join("judged"))
            .into_iter()
            .filter(|name| name != "stale" && name != "absent")
            .collect();
        assert!(held.is_empty(), "{case}: judged holds {held:?}");
        let made = dir.join("judged/absent");
        assert!(
            !made.exists() || entries(&made).is_empty(),
            "{case}: the build wrote under the name it did not make"
        );
    }
}

/// `build` judges PREFIX and measures the archives under it. `configure` and `make` start under
/// the variables of `KEPT` alone, so a destination, a Make setting or a startup file of the
/// caller's environment reaches neither, and the archive lands under PREFIX.
#[test]
fn the_build_starts_configure_and_make_under_its_kept_variables_whatever_its_caller_exports() {
    let tree = Tree::new("install-destinations");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let lib = elsewhere.join("lib");
    let flags = std::format!("libdir={}", lib.display());
    // A stand-in that runs this file as its `BASH_ENV` gets the destination back.
    let startup = root.join("startup.sh");
    let restored = std::format!("export DESTDIR={}\n", elsewhere.display());
    std::fs::write(&startup, restored).unwrap();
    let mut failed = Vec::new();
    for (case, name, value) in [
        ("destdir", "DESTDIR", elsewhere.as_os_str()),
        ("prefix", "prefix", elsewhere.as_os_str()),
        ("bindir", "bindir", lib.as_os_str()),
        ("libdir", "libdir", lib.as_os_str()),
        ("includedir", "includedir", lib.as_os_str()),
        ("config-prefix", "CONFIG_PREFIX", elsewhere.as_os_str()),
        ("config-libdir", "CONFIG_LIBDIR", lib.as_os_str()),
        ("config-shared", "CONFIG_SHARED", OsStr::new("y")),
        ("makeflags", "MAKEFLAGS", OsStr::new(&flags)),
        ("mflags", "MFLAGS", OsStr::new(&flags)),
        ("gnumakeflags", "GNUMAKEFLAGS", OsStr::new(&flags)),
        ("makeoverrides", "MAKEOVERRIDES", OsStr::new(&flags)),
        ("makefiles", "MAKEFILES", lib.as_os_str()),
        ("make", "MAKE", OsStr::new("false")),
        ("make-command", "MAKE_COMMAND", OsStr::new("false")),
        ("bash-env", "BASH_ENV", startup.as_os_str()),
        (
            "target-architecture",
            "TARGET_ARCHITECTURE",
            OsStr::new("native"),
        ),
        ("cxx", "CXX", OsStr::new("false")),
        (
            "pip-index-url",
            "PIP_INDEX_URL",
            OsStr::new("https://elsewhere.invalid/simple"),
        ),
        (
            "pip-config-file",
            "PIP_CONFIG_FILE",
            OsStr::new("/etc/pip.conf"),
        ),
    ] {
        let dir = root.join(case);
        std::fs::create_dir(&dir).unwrap();
        let start = Start {
            variables: &[(name, value), ("CFLAGS", OsStr::new("-O1"))],
            ..Start::plain()
        };
        let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
        if unlisted(root, &built.stderr) {
            return;
        }
        let written = entries(&elsewhere);
        if !written.is_empty() {
            failed.push(std::format!(
                "{case}: the build wrote {written:?} under the destination of {name}"
            ));
            std::fs::remove_dir_all(&elsewhere).unwrap();
            std::fs::create_dir(&elsewhere).unwrap();
        }
        if !built.prefix.join("lib/libspdk_stub.a").is_file() {
            failed.push(std::format!("{case}: PREFIX holds no archive"));
        }
        let reached: BTreeSet<String> = read_if_present(&dir.join("reached"))
            .unwrap_or_default()
            .lines()
            .filter(|name| !SHELL_SET.contains(name))
            .map(ToString::to_string)
            .collect();
        let expected: BTreeSet<String> = ["CC", "CFLAGS", "HOME", "PATH", "TMPDIR"]
            .map(ToString::to_string)
            .into();
        if reached != expected {
            let beside: Vec<&String> = reached.symmetric_difference(&expected).collect();
            failed.push(std::format!(
                "{case}: configure and make started under {reached:?}, which differs from \
                 {expected:?} in {beside:?}"
            ));
        }
        let inputs = built.inputs.unwrap_or_default();
        if !inputs.contains("\ncc stub cc 1.0\nenv CC= CFLAGS=-O1 LDFLAGS=\n") {
            failed.push(std::format!("{case}: the inputs read {inputs:?}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    let kept: Vec<String> = kept_variables().into_iter().collect();
    let names = ["CC", "CFLAGS", "HOME", "LDFLAGS", "PATH", "TMPDIR"];
    assert_eq!(kept, names);
}

/// The lines of the pinned SPDK's `python/Makefile` that form its install recipe.
const PYTHON_MAKEFILE: &str = "setup_cmd = pip install --prefix=$(CONFIG_PREFIX)\n\
    ifneq ($(DESTDIR),)\n\
    setup_cmd += --root $(DESTDIR)\n\
    endif\n\n\
    install:\n\
    \t$(Q)$(setup_cmd) $(SPDK_ROOT_DIR)/python\n";

/// The command-line `setup_cmd=true` takes precedence over both the Makefile assignments and the
/// caller's exported `setup_cmd`.
#[test]
fn the_build_s_make_install_starts_no_pip_whatever_its_caller_exports() {
    let tree = Tree::new("install-no-pip");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let make = std::format!(
        "printf '%s\\n' \"$*\" >> \"$TMPDIR/words/calls\"\n\
         {HONORING_MAKE}\
         real=$(PATH=${{PATH#*:}} command -v make)\n\
         \"$real\" -f \"$TMPDIR/words/python.mk\" \"$@\" \"CONFIG_PREFIX=$base\" \"SPDK_ROOT_DIR=$PWD\"\n"
    );
    build_stubs(&stub, HONORING_CONFIGURE, &make);
    executable(
        &stub,
        "pip",
        "printf '%s\\n' \"$*\" >> \"$TMPDIR/words/pip\"\n",
    );
    let exported: [&[(&str, &OsStr)]; 2] = [&[], &[("setup_cmd", OsStr::new("pip install"))]];
    for (case, variables) in ["unset", "exported"].into_iter().zip(exported) {
        let dir = root.join(case);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("python.mk"), PYTHON_MAKEFILE).unwrap();
        let start = Start {
            variables,
            ..Start::plain()
        };
        let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(
            built.prefix.join("lib/libspdk_stub.a").is_file(),
            "{case}: the stand-in installed no archive: {}",
            built.stderr
        );
        let calls = read_if_present(&dir.join("calls")).unwrap_or_default();
        let install = calls.lines().last().unwrap_or_default();
        assert!(
            install.starts_with("install DESTDIR=") && install.ends_with(" setup_cmd=true"),
            "{case}: make install started with `{install}`: {}",
            built.stderr
        );
        assert_eq!(
            read_if_present(&dir.join("pip")),
            None,
            "{case}: the install recipe started pip: {}",
            built.stderr
        );
    }
}

#[test]
fn the_build_stops_before_git_clone_where_a_program_its_build_starts_prints_no_version() {
    let tree = Tree::new("install-host-programs");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, "", "");
    let mut failed = Vec::new();
    for (machine, program, stops) in [
        ("aarch64", "meson", true),
        ("aarch64", "ninja", true),
        ("aarch64", "autoreconf", true),
        ("aarch64", "nasm", false),
        ("x86_64", "meson", true),
        ("x86_64", "nasm", true),
    ] {
        let named = std::format!("[ \"$*\" = -m ] || exit 1\necho {machine}\n");
        executable(&stub, "uname", &named);
        for (form, body) in [
            ("failing", "echo 'stub 1.0'\nexit 1\n"),
            ("silent", "exit 0\n"),
            ("blank", "echo\necho 'stub 1.0'\n"),
        ] {
            let case = std::format!("{machine}-{program}-{form}");
            executable(&stub, program, body);
            let built = built(root, &case, None);
            executable(&stub, program, &std::format!("echo 'stub {program} 1.0'\n"));
            if unlisted(root, &built.stderr) {
                return;
            }
            let line = std::format!(
                "install.sh: the program {program} prints no version, and this build starts it"
            );
            let refused = !built.success && !built.cloned && built.stderr.contains(&line);
            let passed = built.cloned && !built.stderr.contains(&line);
            if stops != refused || stops == passed {
                failed.push(std::format!(
                    "{case}: cloned {}, success {}: {}",
                    built.cloned,
                    built.success,
                    built.stderr
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn a_stop_signal_that_reaches_the_cleanup_leaves_no_scratch_tree() {
    let tree = Tree::new("install-cleanup-signal");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    executable(
        &stub,
        "rm",
        "printf 'rm\\n' >> \"$TMPDIR/words/removals\"\nkill -s \"$(cat \"$TMPDIR/words/signal\")\" $$\n\
        PATH=${PATH#*:} exec rm \"$@\"\n",
    );
    for signal in ["HUP", "INT", "TERM"] {
        let dir = root.join(signal);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("signal"), signal).unwrap();
        let (prefix, start) = (dir.join("prefix"), Start::plain());
        let built = built_under(root, &dir, &prefix, None, &start, signal);
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(
            built.cloned,
            "{signal}: the build made no tree: {}",
            built.stderr
        );
        assert_eq!(
            read_if_present(&dir.join("removals")).as_deref(),
            Some("rm\n"),
            "{signal}: the build removes its tree with one `rm`: {}",
            built.stderr
        );
        assert!(
            !built.stderr.contains("its removal failed"),
            "{signal}: the build names a tree it removed: {}",
            built.stderr
        );
        let left = scratch_left(root);
        assert!(left.is_empty(), "{signal}: the scratch root holds {left:?}");
    }
}

#[test]
fn a_removal_that_fails_names_the_scratch_tree_that_stays_and_keeps_the_build_s_status() {
    let tree = Tree::new("install-removal-fails");
    let root = &tree.0;
    let (stub, dir) = (root.join("stub"), root.join("case"));
    for made in [&stub, &dir] {
        std::fs::create_dir(made).unwrap();
    }
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    executable(&stub, "git", "touch \"$(dirname \"$0\")/cloned\"\nexit 3\n");
    executable(&stub, "rm", "exit 1\n");
    let built = built_at(root, &dir, &dir.join("prefix"), None);
    if unlisted(root, &built.stderr) {
        return;
    }
    let left = scratch_left(root);
    assert_eq!(left.len(), 1, "{left:?}: {}", built.stderr);
    let line = std::format!(
        "install.sh: the scratch tree {} stays, its removal failed",
        root.join(&left[0]).display()
    );
    assert!(built.stderr.contains(&line), "{}", built.stderr);
    assert_eq!(built.code, Some(3), "{}", built.stderr);
}

/// The shell that runs `build` starts with HUP, INT and TERM at their default action. `probes` counts attempted
/// `sleep 0.1` calls, including the failed call in `failing`, and the stand-in `make` of each row with a count
/// ignores TERM.
#[test]
fn a_signal_of_the_shell_that_runs_the_build_ends_the_job_and_installs_nothing() {
    let tree = Tree::new("install-term");
    let root = &tree.0;
    let (stub, startup) = (root.join("stub"), root.join("startup.sh"));
    std::fs::create_dir(&stub).unwrap();
    std::fs::write(&startup, "set +B\ndeclare -i stopped\n").unwrap();
    let make = std::format!(
        "printf '%s\\n' \"${{1:-}}\" >> \"$TMPDIR/words/steps\"\n\
         [ \"${{1:-}}\" != \"$(cat \"$TMPDIR/words/at\")\" ] || . \"$TMPDIR/words/kill\"\n\
         {HONORING_MAKE}"
    );
    build_stubs(&stub, HONORING_CONFIGURE, &make);
    executable(
        &stub,
        "sleep",
        "printf '%s\\n' \"$1\" >> \"$TMPDIR/words/sleeps\"\n\
         [ \"$1\" != 0.1 ] || [ ! -e \"$TMPDIR/words/failing\" ] || exit 1\n\
         PATH=${PATH#*:} exec sleep \"$@\"\n",
    );
    let kill = "up() { sed -n 's/^PPid:[[:space:]]*//p' \"/proc/$1/status\"; }\n\
                shell=$PPID\n\
                while [ \"$(cat \"/proc/$(up \"$shell\")/comm\")\" = bash ]; do shell=$(up \"$shell\"); done\n\
                kill -s \"$(cat \"$TMPDIR/words/signal\")\" \"$shell\"\n\
                for _ in $(seq 2400); do\n  \
                case $(sed -n 's/^State:[[:space:]]*//p' \"/proc/$shell/status\" 2>/dev/null) in\n    \
                ''|Z*) echo > \"$TMPDIR/words/outlived\"; break ;;\n  esac\n  \
                sleep 0.05\ndone\n";
    let under = [("BASH_ENV", startup.as_os_str())];
    for (case, signal, code, at, steps, probes) in [
        ("compile", "TERM", 143, "-j1", "-j1\n", None),
        ("install", "TERM", 143, "install", "-j1\ninstall\n", None),
        ("hangup", "HUP", 129, "-j1", "-j1\n", None),
        ("interrupt", "INT", 130, "install", "-j1\ninstall\n", None),
        ("ignoring", "TERM", 143, "-j1", "-j1\n", Some(50)),
        ("failing", "TERM", 143, "-j1", "-j1\n", Some(1)),
        ("startup", "TERM", 143, "-j1", "-j1\n", Some(50)),
    ] {
        let dir = root.join(case);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("at"), at).unwrap();
        std::fs::write(dir.join("signal"), signal).unwrap();
        if case == "failing" {
            std::fs::write(dir.join("failing"), "").unwrap();
        }
        let kill = match probes {
            Some(_) => std::format!("trap '' TERM\n{kill}"),
            None => kill.to_string(),
        };
        std::fs::write(dir.join("kill"), kill).unwrap();
        let start = Start {
            variables: &under[..usize::from(case == "startup")],
            ..Start::plain()
        };
        let prefix = dir.join("prefix");
        let built = built_under(root, &dir, &prefix, None, &start, "HUP,INT,TERM");
        if unlisted(root, &built.stderr) {
            return;
        }
        let line = std::format!("install.sh: the signal {signal} stops the build");
        assert_eq!(built.code, Some(code), "{case}: {}", built.stderr);
        assert!(built.stderr.contains(&line), "{case}: {}", built.stderr);
        let sleeps = read_if_present(&dir.join("sleeps")).unwrap_or_default();
        let slept = sleeps.lines().filter(|operand| *operand == "0.1").count();
        assert!(
            probes.is_none_or(|probes| probes == slept),
            "{case}: the stop slept {slept} times for 0.1 seconds: {}",
            built.stderr
        );
        assert_eq!(
            read_if_present(&dir.join("steps")).as_deref(),
            Some(steps),
            "{case}: {}",
            built.stderr
        );
        assert_eq!(
            read_if_present(&dir.join("outlived")),
            None,
            "{case}: the stand-in make runs behind the exit of the shell that runs the build"
        );
        assert!(
            !built.prefix.exists() || entries(&built.prefix).is_empty(),
            "{case}: PREFIX holds an entry made behind the signal"
        );
        let left = scratch_left(root);
        assert!(left.is_empty(), "{case}: the scratch root holds {left:?}");
    }
}

/// The startup file starts a background child in the shell that runs `build`. The child holds a lock on
/// `child` in the case's directory until its loop finds `hold` missing there or completes 1,200 sleeps of
/// 0.1 seconds each.
const STARTUP_CHILD: &str = "case ${BASH_EXECUTION_STRING-} in source*)\n\
    exec 9> \"$TMPDIR/words/child\" && flock -n 9\n\
    (for _ in $(seq 1200); do [ -e \"$TMPDIR/words/hold\" ] || break; sleep 0.1 9>&-; done) > /dev/null 2>&1 &\n\
    exec 9>&- ;; esac\n";

/// `locked` reports whether a process holds the `flock` lock on `file`, and `None` where `file` does not exist.
fn locked(file: &Path) -> Option<bool> {
    let opened = match std::fs::File::open(file) {
        Ok(opened) => opened,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => std::panic!("{}: {error}", file.display()),
    };
    match opened.try_lock() {
        Ok(()) => Some(false),
        Err(std::fs::TryLockError::WouldBlock) => Some(true),
        Err(std::fs::TryLockError::Error(error)) => std::panic!("{}: {error}", file.display()),
    }
}

/// The failing `make install` leaves a `sleep` running in the job's process group. The build's stop ends that
/// process.
#[test]
fn a_step_of_the_build_s_job_that_fails_behind_a_staged_entry_ends_the_build_at_its_status() {
    let tree = Tree::new("install-failed-step");
    let root = &tree.0;
    let (stub, startup) = (root.join("stub"), root.join("startup"));
    std::fs::create_dir(&stub).unwrap();
    let staging = "find \"$stage\" -type f -printf '%f\\n' > \"$TMPDIR/words/staged\"\n\
                   exec 9> \"$TMPDIR/words/left\" && flock -n 9\n\
                   sleep 60 > /dev/null 2>&1 &\nexit 7\n";
    build_stubs(
        &stub,
        HONORING_CONFIGURE,
        &std::format!("{HONORING_MAKE}{staging}"),
    );
    let under = [("BASH_ENV", startup.as_os_str())];
    for (case, declared) in [
        ("plain", None),
        ("integer", Some("declare -i group")),
        ("reference", Some("declare -n group=tree")),
    ] {
        let dir = root.join(case);
        let prefix = dir.join("prefix");
        std::fs::create_dir_all(&prefix).unwrap();
        std::fs::write(dir.join("hold"), "").unwrap();
        let text = std::format!("{}\n{STARTUP_CHILD}", declared.unwrap_or_default());
        std::fs::write(&startup, text).unwrap();
        let start = Start {
            variables: &under[..usize::from(declared.is_some())],
            ..Start::plain()
        };
        let built = built_under(root, &dir, &prefix, None, &start, "TERM");
        let (runs, left) = (locked(&dir.join("child")), locked(&dir.join("left")));
        std::fs::remove_file(dir.join("hold")).unwrap();
        if unlisted(root, &built.stderr) {
            return;
        }
        assert_eq!(
            read_if_present(&dir.join("staged")).as_deref(),
            Some("libspdk_stub.a\n"),
            "{case}: the failing step staged no archive: {}",
            built.stderr
        );
        assert_eq!(built.code, Some(7), "{case}: {}", built.stderr);
        assert_eq!(
            left,
            Some(false),
            "{case}: the process the failing step left in the job's group runs behind the build's exit"
        );
        assert_eq!(
            runs,
            declared.map(|_| true),
            "{case}: the build's end waits for the child of the startup file, or ends it"
        );
        assert!(
            entries(&prefix).is_empty(),
            "{case}: PREFIX holds an entry of a build whose job failed"
        );
        let left = scratch_left(root);
        assert!(left.is_empty(), "{case}: the scratch root holds {left:?}");
    }
}

/// Until `build` starts its job, `$!` names the startup file's child. The stand-in `git` fails at the clone,
/// before `build` starts the job.
#[test]
fn a_step_that_fails_ahead_of_the_build_s_job_leaves_the_child_of_the_startup_file_running() {
    let tree = Tree::new("install-failed-clone");
    let root = &tree.0;
    let (stub, startup) = (root.join("stub"), root.join("startup"));
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    executable(&stub, "git", "touch \"$(dirname \"$0\")/cloned\"\nexit 3\n");
    for (case, declared) in [("plain", ""), ("integer", "declare -i starting\n")] {
        let dir = root.join(case);
        let prefix = dir.join("prefix");
        std::fs::create_dir_all(&prefix).unwrap();
        std::fs::write(dir.join("hold"), "").unwrap();
        std::fs::write(&startup, std::format!("{declared}{STARTUP_CHILD}")).unwrap();
        let start = Start {
            variables: &[("BASH_ENV", startup.as_os_str())],
            ..Start::plain()
        };
        let built = built_under(root, &dir, &prefix, None, &start, "TERM");
        let runs = locked(&dir.join("child"));
        std::fs::remove_file(dir.join("hold")).unwrap();
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(built.cloned, "{case}: no clone started: {}", built.stderr);
        assert_eq!(built.code, Some(3), "{case}: {}", built.stderr);
        assert_eq!(
            runs,
            Some(true),
            "{case}: the build's end waits for the child of the startup file, or ends it"
        );
        assert!(
            entries(&prefix).is_empty(),
            "{case}: PREFIX holds an entry of a build whose clone failed"
        );
        let left = scratch_left(root);
        assert!(left.is_empty(), "{case}: the scratch root holds {left:?}");
    }
}

#[test]
fn a_signal_of_the_build_s_process_group_at_the_copy_ends_the_build_behind_a_whole_copy() {
    let tree = Tree::new("install-copy-signal");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let measurable = "mkdir -p \"${into%/lib}/include/spdk\" && : > \"$into/librte_stub.a\"\n\
        echo '#define SPDK_CONFIG_ARCH native' > \"${into%/lib}/include/spdk/config.h\"\n\
        echo '#define RTE_MACHINE native' > \"${into%/lib}/include/rte_build_config.h\"\n";
    build_stubs(
        &stub,
        HONORING_CONFIGURE,
        &std::format!("{HONORING_MAKE}{measurable}"),
    );
    executable(&stub, "readelf", "echo '  [     0]  GCC: (stand-in) 1.0'\n");
    let signalling = "if [ \"${1:-}\" = -a ]; then\n\
        up() { sed -n 's/^PPid:[[:space:]]*//p' \"/proc/$1/status\"; }\n\
        shell=$PPID\n\
        while [ \"$(cat \"/proc/$(up \"$shell\")/comm\")\" = bash ]; do shell=$(up \"$shell\"); done\n\
        read -r _ _ _ _ group _ < \"/proc/$shell/stat\"\n\
        [ \"$group\" = \"$shell\" ] || exit 99\n\
        echo \"$group\" > \"$TMPDIR/words/group\"\n\
        kill -s \"$(cat \"$TMPDIR/words/signal\")\" -- \"-$group\"\nfi\n\
        PATH=${PATH#*:} exec cp \"$@\"\n";
    executable(&stub, "cp", signalling);
    let handling = "if [ -e \"$TMPDIR/words/group\" ]; then\n\
        echo >> \"$TMPDIR/words/handled\"\n\
        signal=$(cat \"$TMPDIR/words/signal\")\n\
        env \"--default-signal=$signal\" bash -c 'trap \"exit 1\" \"$1\"; kill -s \"$1\" -- \"-$2\"' \\\n\
        handler \"$signal\" \"$(cat \"$TMPDIR/words/group\")\" || exit 1\nfi\n\
        PATH=${PATH#*:} exec rustup \"$@\"\n";
    executable(&stub, "rustup", handling);
    for (case, signal, code) in [
        ("hangup", "HUP", 129),
        ("interrupt", "INT", 130),
        ("term", "TERM", 143),
    ] {
        let dir = root.join(case);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("signal"), signal).unwrap();
        let (prefix, start) = (dir.join("prefix"), Start::plain());
        let built = built_under(root, &dir, &prefix, None, &start, "HUP,INT,TERM");
        if unlisted(root, &built.stderr) {
            return;
        }
        let line = std::format!("install.sh: the signal {signal} stops the build");
        for mark in ["group", "handled"] {
            assert!(
                dir.join(mark).is_file(),
                "{case}: no stand-in wrote `{mark}`, so one sent no {signal}: {}",
                built.stderr
            );
        }
        assert_eq!(built.code, Some(code), "{case}: {}", built.stderr);
        assert!(built.stderr.contains(&line), "{case}: {}", built.stderr);
        let record = read_if_present(&prefix.join("share/spdk-sys/build.txt")).unwrap_or_default();
        assert!(
            prefix.join("lib/libspdk_stub.a").is_file()
                && built.inputs.is_some()
                && record.starts_with("Source: SPDK ")
                && record.contains("\nArchive: "),
            "{case}: PREFIX holds a part of the copy, with the record `{record}`: {}",
            built.stderr
        );
        let left = scratch_left(root);
        assert!(left.is_empty(), "{case}: the scratch root holds {left:?}");
    }
}

/// The stand-in `pkg-config` names the core of one of the checkout's install records and answers
/// every other query with an empty line, a list of no words, so `record` makes its scratch
/// directory before it refuses that record's target line.
/// The command resets `signals` to their default action and writes its shell's process ID to `shell` in
/// the returned stub directory.
fn recording(root: &Path, signals: &str) -> (PathBuf, Command) {
    let (stub, prefix) = (root.join("stub"), root.join("prefix"));
    let share = prefix.join("share/spdk-sys");
    for made in [&stub, &prefix.join("include"), &share] {
        std::fs::create_dir_all(made).unwrap();
    }
    let target = std::format!("{}-unknown-linux-gnu-", std::env::consts::ARCH);
    let installs = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generated/installs");
    let named = |name: OsString| name.to_str()?.strip_prefix(&target).map(str::to_string);
    let core = entries(&installs).into_iter().find_map(named).unwrap();
    // The reader starts `pkg-config` without its caller's variables, so the stand-in names the
    // prefix by its own place beside `prefix`.
    let flags = std::format!(
        "prefix=$(cd \"${{0%/*}}/../prefix\" && pwd) || exit\ncase \"$*\" in\n  \
         --cflags*) echo \"-I$prefix/include -mcpu={core}\" ;;\n  \
         --variable=includedir*) echo \"$prefix/include\" ;;\n  *) echo ;;\nesac\n"
    );
    executable(&stub, "pkg-config", &flags);
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    let source = std::format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    std::fs::write(share.join("build.txt"), source).unwrap();
    let through = r#"echo $$ > "$2/shell" && exec env "--default-signal=$3" bash "$0" record "$1""#;
    let mut record = bash(&stub);
    record.args(["-c", through]).arg(script()).arg(&prefix);
    record.arg(&stub).arg(signals);
    (stub, record)
}

/// A space, tab or line feed in `root` puts a second word, or a byte outside a word, into an answer of
/// the stand-in `pkg-config`, so `record` stops at the reader's refusal of that answer: of the flags by
/// a tab or a line feed (row A4), or of the include root by its count of words (row A6). No other
/// refusal of the reader, as of a `pkg-config` that did not start, ends a case here.
#[track_caller]
fn split_at_a_blank(root: &Path, stderr: &str) -> bool {
    if !root.to_string_lossy().contains([' ', '\t', '\n']) {
        return false;
    }
    let flags =
        "native-install: pkg-config --cflags libdpdk spdk_nvme spdk_env_dpdk answered the byte ";
    let words = "native-install: pkg-config --variable=includedir libdpdk answered ";
    assert!(
        (stderr.contains(flags) && stderr.contains(" (row A4 "))
            || (stderr.contains(words)
                && stderr.contains(" words where the query has one value (row A6 ")),
        "{stderr}"
    );
    true
}

#[test]
fn a_stop_signal_that_reaches_the_cleanup_of_record_leaves_no_scratch_directory() {
    for signal in ["HUP", "INT", "TERM"] {
        let tree = Tree::new("record-cleanup-signal");
        let root = &tree.0;
        let (stub, mut record) = recording(root, signal);
        let stopping = std::format!(
            "printf 'rm\\n' >> \"$(dirname \"$0\")/removals\"\nkill -s {signal} $$\n\
            PATH=${{PATH#*:}} exec rm \"$@\"\n"
        );
        executable(&stub, "rm", &stopping);
        let recorded = record.output().unwrap();
        let stderr = String::from_utf8_lossy(&recorded.stderr);
        if split_at_a_blank(root, &stderr) {
            return;
        }
        assert!(
            stderr.contains(", not this install's `Target: "),
            "{signal}: record stops at another line than the record's target line: {stderr}"
        );
        assert_eq!(
            read_if_present(&stub.join("removals")).as_deref(),
            Some("rm\n"),
            "{signal}: record removes its scratch directory with one `rm`: {stderr}"
        );
        let left = scratch_left(root);
        assert!(left.is_empty(), "{signal}: the scratch root holds {left:?}");
    }
}

/// When `record` invokes `cp` with `--` as its first argument, the stub sends the selected signal to the
/// shell PID stored in `shell`.
#[test]
fn a_signal_of_the_shell_that_runs_record_ends_record_before_the_script_exits() {
    let tree = Tree::new("record-signal");
    let kill = "if [ \"${1:-}\" = -- ]; then\n  here=$(dirname \"$0\")\n  \
                shell=$(cat \"$here/shell\")\n  \
                kill -s \"$(cat \"$here/signal\")\" \"$shell\"\n  \
                for _ in $(seq 2400); do\n    \
                case $(sed -n 's/^State:[[:space:]]*//p' \"/proc/$shell/status\" 2>/dev/null) in\n      \
                ''|Z*) echo > \"$here/outlived\"; break ;;\n    esac\n    \
                sleep 0.05\n  done\nfi\nPATH=${PATH#*:} exec cp \"$@\"\n";
    let counting = "printf '%s\\n' \"$1\" >> \"$(dirname \"$0\")/sleeps\"\nPATH=${PATH#*:} exec sleep \"$@\"\n";
    for (case, signal, code, probes) in [
        ("term", "TERM", 143, None),
        ("hangup", "HUP", 129, None),
        ("interrupt", "INT", 130, None),
        ("ignoring", "TERM", 143, Some(50)),
    ] {
        let dir = tree.0.join(case);
        std::fs::create_dir(&dir).unwrap();
        let (stub, mut record) = recording(&dir, "HUP,INT,TERM");
        let kill = match probes {
            Some(_) => std::format!("trap '' TERM\n{kill}"),
            None => kill.to_string(),
        };
        executable(&stub, "cp", &kill);
        executable(&stub, "sleep", counting);
        std::fs::write(stub.join("signal"), signal).unwrap();
        let recorded = record.output().unwrap();
        let stderr = String::from_utf8_lossy(&recorded.stderr);
        if split_at_a_blank(&dir, &stderr) {
            return;
        }
        let line = std::format!("install.sh: the signal {signal} stops record");
        assert_eq!(recorded.status.code(), Some(code), "{case}: {stderr}");
        assert!(stderr.contains(&line), "{case}: {stderr}");
        let sleeps = read_if_present(&stub.join("sleeps")).unwrap_or_default();
        let slept = sleeps.lines().filter(|operand| *operand == "0.1").count();
        assert!(
            probes.is_none_or(|probes| probes == slept),
            "{case}: the stop slept {slept} times for 0.1 seconds: {stderr}"
        );
        assert_eq!(
            read_if_present(&stub.join("outlived")),
            None,
            "{case}: the stand-in cp runs behind the script's exit: {stderr}"
        );
        let left = scratch_left(&dir);
        assert!(left.is_empty(), "{case}: the scratch root holds {left:?}");
    }
}

/// `script` gives the word a terminal, and `stty tostop` makes that terminal stop a background job at its
/// first write.
#[test]
fn record_ends_on_a_terminal_that_stops_a_background_job_at_its_first_write() {
    let tree = Tree::new("record-tostop");
    let root = &tree.0;
    let (stub, _) = recording(root, "TTOU");
    let word = r#"stty tostop && exec env --default-signal=TTOU bash "$STUB_SCRIPT" record "$STUB_PREFIX""#;
    let mut under = bash(&stub);
    under.args(["-c", r#"exec timeout 60 script -qec "$0" /dev/null"#, word]);
    under.env("STUB_SCRIPT", script());
    under.env("STUB_PREFIX", root.join("prefix"));
    let recorded = under.stdin(std::process::Stdio::null()).output().unwrap();
    let shown = String::from_utf8_lossy(&recorded.stdout);
    if split_at_a_blank(root, &shown) {
        return;
    }
    assert!(
        shown.contains(", not this install's `Target: "),
        "record wrote no refusal of the record's target line to the terminal: {shown}"
    );
    assert_eq!(recorded.status.code(), Some(1), "{shown}");
    let left = scratch_left(root);
    assert!(left.is_empty(), "the scratch root holds {left:?}");
}

#[test]
fn the_build_s_job_writes_to_a_terminal_that_stops_a_background_job_at_its_first_write() {
    let tree = Tree::new("install-tostop");
    let root = &tree.0;
    let (stub, dir) = (root.join("stub"), root.join("case"));
    for made in [&stub, &dir] {
        std::fs::create_dir(made).unwrap();
    }
    std::os::unix::fs::symlink(&dir, root.join("words")).unwrap();
    let configure = std::format!("{HONORING_CONFIGURE}echo 'a line of configure'\n");
    build_stubs(&stub, &configure, HONORING_MAKE);
    let word = r#"stty tostop && exec env --default-signal=TTOU bash -c "$STUB_TEXT" "$STUB_SCRIPT" /dev/null/midr_el1 "$STUB_PREFIX""#;
    let mut under = bash(&stub);
    under.args(["-c", r#"exec timeout 60 script -qec "$0" /dev/null"#, word]);
    under.env(
        "STUB_TEXT",
        r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
    );
    under.env("STUB_SCRIPT", script());
    under.env("STUB_PREFIX", dir.join("prefix"));
    let built = under.stdin(std::process::Stdio::null()).output().unwrap();
    let shown = String::from_utf8_lossy(&built.stdout);
    if unlisted(root, &shown) {
        return;
    }
    assert!(
        shown.contains("a line of configure"),
        "the stand-in configure wrote no line to the terminal: {shown}"
    );
    assert!(
        shown.contains("install.sh: the install records no configure settings"),
        "the build ended ahead of its measure: {shown}"
    );
    assert_eq!(built.status.code(), Some(1), "{shown}");
    let left = scratch_left(root);
    assert!(left.is_empty(), "the scratch root holds {left:?}");
}

/// `configure` must receive the `LDFLAGS` value recorded in `build-inputs.txt` even when
/// `BASH_ENV` sets it as a shell-local variable.
#[test]
fn the_build_gives_configure_the_flags_its_inputs_record_where_its_shell_holds_them_unexported() {
    let tree = Tree::new("install-unexported");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let configure = std::format!(
        "{HONORING_CONFIGURE}printf %s \"${{LDFLAGS-}}\" > \"$TMPDIR/words/ldflags\"\n"
    );
    build_stubs(&stub, &configure, HONORING_MAKE);
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "LDFLAGS=-Wl,--as-needed\n").unwrap();
    let dir = root.join("case");
    std::fs::create_dir(&dir).unwrap();
    let start = Start {
        variables: &[("BASH_ENV", startup.as_os_str())],
        ..Start::plain()
    };
    let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
    if unlisted(root, &built.stderr) {
        return;
    }
    let reached = read_if_present(&dir.join("ldflags"));
    assert_eq!(
        reached.as_deref(),
        Some("-Wl,--as-needed"),
        "{}",
        built.stderr
    );
    let inputs = built.inputs.unwrap_or_default();
    assert!(
        inputs.contains("\nenv CC= CFLAGS= LDFLAGS=-Wl,--as-needed\n"),
        "{inputs:?}"
    );
}

/// `native/install.sh record` checks the controlled build's `build.txt` for exactly one `Source`
/// line, which names the script's pinned commits, and holds an install to the include-root rule its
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
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    let source = std::format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    let other = std::format!("Source: SPDK {spdk} DPDK {}\n", "0".repeat(40));
    let unpinned = std::format!("not the pinned SPDK {spdk} and DPDK {dpdk}");
    for (build, reason) in [
        ("Patches: p\n", "names its Source 0 times"),
        (
            "Source: SPDK a DPDK b\nSource: SPDK a DPDK b\n",
            "names its Source 2 times",
        ),
        ("Source: \nPatches: p\n", "names an empty Source"),
        ("Source: SPDK a DPDK b\n", unpinned.as_str()),
        (other.as_str(), unpinned.as_str()),
    ] {
        std::fs::write(share.join("build.txt"), build).unwrap();
        let stderr = record();
        assert!(stderr.contains(reason), "{build:?}: {stderr}");
    }
    std::fs::write(share.join("build.txt"), source).unwrap();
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
    // The flags open with the include root once, and the root is a directory beside the install's
    // `include`, whose headers the digest would read for the archives under `lib`.
    for name in ["include", "other"] {
        std::fs::create_dir(root.join(name)).unwrap();
    }
    for name in ["libdpdk", "spdk_nvme", "spdk_env_dpdk"] {
        std::fs::write(
            pc.join(std::format!("{name}.pc")),
            std::format!(
                "prefix={0}\nincludedir=${{prefix}}/other\nlibdir=${{prefix}}/lib\nName: {name}\n\
                 Description: {name}\nVersion: 1\nCflags: -I${{includedir}} -mcpu=stub\n\
                 Libs: -L${{libdir}}\n",
                root.display()
            ),
        )
        .unwrap();
    }
    let stderr = record();
    assert!(
        stderr.contains(&std::format!(
            "the install's pkg-config names the include root {0}/other, which is another \
             directory than {0}/include",
            root.display()
        )),
        "{stderr}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// `native/install.sh record` names the install record by the host's target, the first `-mcpu` or
/// `-march` value of the install's flags and `-asan` for an install that links `-lasan`. For a
/// core with no install record it exits 1 and names the missing record and the route on: the
/// regeneration in a private checkout, with the variable that points `regenerate.sh` at this
/// install, since the script reads `/usr/local/lib/pkgconfig` without it; and on an x86-64
/// host, where a stand-in `uname` names the machine, the build of the portable install behind
/// that, with the condition under which its install selects a record. On an AArch64 host the
/// line goes by the machine that the install's `rte_build_config.h` defines, which the crate's
/// CPU guard reads, and not by the `-mcpu` word: an install of `-mcpu=neoverse-v1+crypto`
/// whose header defines `neoverse-v1` is sent to the regeneration; a generic one, whose header
/// defines `armv8a`, is told its machine and the guard's three and sent to no route; and an
/// install whose header shows no definition gets the regeneration under the guard's condition.
/// A line that held the guard to three `-mcpu` words sends the first of them away, and one
/// that sent every core to `regenerate.sh` sends the builder of the second round a loop.
/// A flags answer of no word, which `pkg-config` prints for package files whose `Cflags` name
/// nothing, passes the reader, and `record` refuses it by its rule that the flags name a core.
/// `-lasan` is one whole word of libdpdk's libraries: an install that links `-lasan2` is an
/// ordinary one. The answer alone decides it: every row runs under a `PATH` whose `grep` fails
/// the lookup of that word as a whole line, with status 2, and hands every other search on, so a
/// `record` that asked a `grep` for the word would take the ASan install for an ordinary one.
#[test]
fn record_refuses_an_install_whose_core_no_install_record_holds() {
    let tree = Tree::new("install-record-core");
    let root = &tree.0;
    let (pc, share) = (root.join("lib/pkgconfig"), root.join("share/spdk-sys"));
    let stub = root.join("stub");
    for directory in [&pc, &share, &root.join("include"), &stub] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let failing = "[ \"$*\" != '-qxF -- -lasan' ] || exit 2\nPATH=${PATH#*:} exec grep \"$@\"\n";
    executable(&stub, "grep", failing);
    let inherited = std::env::var_os("PATH").unwrap();
    let led = std::iter::once(stub).chain(std::env::split_paths(&inherited));
    let path = std::env::join_paths(led).unwrap();
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    std::fs::write(
        share.join("build.txt"),
        std::format!("Source: SPDK {spdk} DPDK {dpdk}\n"),
    )
    .unwrap();
    // A copy of the crate that holds no record: each row's record is absent there, a shipped
    // core's among them, whatever records the checkout holds.
    let top = root.join("top");
    crate_copy(&top.join("crates/spdk-sys"));
    linked_launcher(&top);
    let copied = top.join("crates/spdk-sys/native/install.sh");
    let named = " -I${includedir} -mcpu=kestrike-stub -march=native";
    let graviton2 = " -I${includedir} -mcpu=neoverse-n1";
    let graviton3 = " -I${includedir} -mcpu=neoverse-v1+crypto";
    let generic = " -I${includedir} -march=armv8-a+crc";
    let header = root.join("include/rte_build_config.h");
    // The regeneration as the line names it, with the install's own metadata directory.
    let regeneration = std::format!(
        "in a private checkout on a host that regenerate.sh serves, \
         SPDK_PKG_CONFIG_PATH={} crates/spdk-sys/regenerate.sh writes this install's record \
         (the script reads /usr/local/lib/pkgconfig where that variable is unset)",
        pc.display()
    );
    // The portable build as the line names it on x86-64, with the option of a sanitized install.
    let portable = |option: &str| {
        std::format!(
            "; or crates/spdk-sys/native/install.sh build PREFIX \
             --target-arch=x86-64-v2{option}, where PREFIX is another absolute path, absent or \
             an empty directory, builds the portable install, which selects a shipped \
             record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to \
             PREFIX/lib/pkgconfig"
        )
    };
    // What the line says of the CPU guard on AArch64: the condition, where the header shows no
    // definition, and the refusal of a header that defines another machine.
    let guarded = std::format!(
        "where {0}/include/rte_build_config.h defines RTE_MACHINE as neoverse-n1, neoverse-v1 \
         or neoverse-v2, the machines that the crate's CPU guard, \
         crates/spdk-sys/native/cpu.c, holds a rule for, ",
        root.display()
    );
    let unguarded = |defined: &str| {
        std::format!(
            "no route goes on for this install: {}/include/rte_build_config.h defines \
             RTE_MACHINE as \"{defined}\", and the crate's CPU guard, \
             crates/spdk-sys/native/cpu.c, which the crate's build compiles against that \
             header, holds a rule for neoverse-n1, neoverse-v1 and neoverse-v2 alone",
            root.display()
        )
    };
    // The install's flags, a word of its libraries, its record's core and the machine its
    // header defines, or none for an install of no such header.
    let rows = [
        (named, "", Some("kestrike-stub"), None),
        (named, " -lasan", Some("kestrike-stub-asan"), None),
        (named, " -lasan2", Some("kestrike-stub"), None),
        (graviton2, "", Some("neoverse-n1"), Some("neoverse-n1")),
        (
            graviton3,
            "",
            Some("neoverse-v1+crypto"),
            Some("neoverse-v1"),
        ),
        (generic, "", Some("armv8-a+crc"), Some("armv8a")),
        ("", "", None, None),
    ];
    for (machine, (flags, libs, core, defined)) in ["aarch64", "x86_64"]
        .into_iter()
        .flat_map(|machine| rows.map(|row| (machine, row)))
    {
        let route = match (machine, libs, defined) {
            ("x86_64", " -lasan", _) => {
                std::format!("{regeneration}{}", portable(" --enable-asan"))
            }
            ("x86_64", _, _) => std::format!("{regeneration}{}", portable("")),
            (_, _, None) => std::format!("{guarded}{regeneration}"),
            (_, _, Some("armv8a")) => unguarded("armv8a"),
            _ => regeneration.clone(),
        };
        match defined {
            Some(defined) => {
                let text = std::format!("#define RTE_MACHINE \"{defined}\"\n");
                std::fs::write(&header, text).unwrap();
            }
            None => drop(std::fs::remove_file(&header)),
        }
        let answering = std::format!(
            "[ \"$*\" != -m ] || {{ echo {machine}; exit; }}\nPATH=${{PATH#*:}} exec uname \"$@\"\n"
        );
        executable(&root.join("stub"), "uname", &answering);
        let line = core.map_or_else(
            || "install.sh: the install's flags name no -mcpu or -march core\n".to_string(),
            |core| {
                let record = std::format!("{machine}-unknown-linux-gnu-{core}");
                std::format!(
                    "install.sh: no install record src/generated/installs/{record}; {route}\n"
                )
            },
        );
        for name in ["libdpdk", "spdk_nvme", "spdk_env_dpdk"] {
            std::fs::write(
                pc.join(std::format!("{name}.pc")),
                std::format!(
                    "prefix={}\nincludedir=${{prefix}}/include\nlibdir=${{prefix}}/lib\n\
                     Name: {name}\nDescription: {name}\nVersion: 1\n\
                     Cflags:{flags}\n\
                     Libs: -L${{libdir}}{libs}\n",
                    root.display()
                ),
            )
            .unwrap();
        }
        let refused = Command::new("bash")
            .arg(&copied)
            .arg("record")
            .arg(root)
            .env("PATH", &path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(
            refused.status.code(),
            Some(1),
            "{machine} {core:?}: {stderr}"
        );
        assert!(stderr.contains(&line), "{machine} {core:?}: {stderr}");
    }
}

/// An install that selects a record by its name and whose flags are not that record's is
/// refused by the record's target line, and the line names the routes that
/// `native/refusal.rs` names for the same mismatch, each with its condition. The first install
/// is a portable one whose flags hold the `-mno-avx512f` that the pinned DPDK's configuration
/// adds for a toolchain that fails its probe, in the order that configuration writes its
/// flags, ahead of `-mrtm`: its line names the regeneration in a private checkout, with the
/// variable that names this install, in the place of the record of that name, and `record`
/// behind it under its condition, and it names no build of an install, since this one is a
/// portable install already. The second is a native install with `-DNDEBUG` behind the native
/// record's flags: its line names the same regeneration and the portable build as well, with
/// the condition under which that build's install selects a record. A line that ended at the
/// two target lines leaves the builder no route; one that named the portable build for the
/// first install, or kept it from a line written in another order alone, sends that builder
/// round a loop; and one that named the regeneration alone for the second gives another
/// instruction than the build's refusal of the same install. Each record keeps its bytes.
///
/// The crate is a copy that holds the two shipped records, and a stand-in `uname` names the
/// machine. The label of the case's tree holds a blank, so the tree's own directory, which
/// the scratch helper makes at mode 0700, holds the blank and is the scratch directory of
/// each row. The metadata and `record` name the prefix through a link in the crate's copy,
/// by the spelling `/proc/self/cwd/linked`: the script enters its crate, and the reader and
/// `pkg-config` start there, so that one spelling of no blank leads each of them to the
/// prefix, `pkg-config` answers with words the reader takes, and each row reaches its line.
/// The link and the prefix stand inside the case's guarded tree. A case that named the
/// prefix by its own path gets an answer that the blank parts, and neither row reaches its
/// line. One that held the blank in a directory it made below the tree gives the script a
/// scratch directory of the umask's mode, which the script refuses under a umask of 002.
#[test]
fn record_sends_a_portable_install_of_other_flags_to_the_regeneration_and_to_no_build() {
    let tree = Tree::new("install-record flags");
    let root = &tree.0;
    let (stub, prefix) = (root.join("stub"), root.join("prefix"));
    let (pc, share) = (prefix.join("lib/pkgconfig"), prefix.join("share/spdk-sys"));
    for directory in [&pc, &share, &prefix.join("include"), &stub] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let answering =
        "[ \"$*\" != -m ] || { echo x86_64; exit; }\nPATH=${PATH#*:} exec uname \"$@\"\n";
    executable(&stub, "uname", answering);
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    let source = std::format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    std::fs::write(share.join("build.txt"), source).unwrap();
    let top = root.join("top");
    let krate = top.join("crates/spdk-sys");
    crate_copy(&krate);
    linked_launcher(&top);
    let installs = krate.join("src/generated/installs");
    std::fs::create_dir_all(&installs).unwrap();
    let shipped = |name: &str| checked_text(&shipped_installs().join(name));
    for name in [PORTABLE, NATIVE] {
        std::fs::write(installs.join(name), shipped(name)).unwrap();
    }
    std::os::unix::fs::symlink(&prefix, krate.join("linked")).unwrap();
    let alias = Path::new("/proc/self/cwd/linked");
    let at = alias.display();
    let portable = "; or crates/spdk-sys/native/install.sh build PREFIX \
                    --target-arch=x86-64-v2, where PREFIX is another absolute path, absent or \
                    an empty directory, builds the portable install, which selects a \
                    shipped record where its flags are that record's; set SPDK_PKG_CONFIG_PATH \
                    to PREFIX/lib/pkgconfig";
    // The record the install's core names, the words of its flags behind the forced header,
    // and the portable build where the line names it.
    for (name, words, build) in [
        (PORTABLE, "-march=x86-64-v2 -mno-avx512f -mrtm", ""),
        (NATIVE, "-march=native -mrtm -DNDEBUG", portable),
    ] {
        for package in ["libdpdk", "spdk_nvme", "spdk_env_dpdk"] {
            std::fs::write(
                pc.join(std::format!("{package}.pc")),
                std::format!(
                    "prefix={at}\nincludedir=${{prefix}}/include\nlibdir=${{prefix}}/lib\n\
                     Name: {package}\nDescription: {package}\nVersion: 1\n\
                     Cflags: -I${{includedir}} -include rte_config.h {words}\n\
                     Libs: -L${{libdir}}\n"
                ),
            )
            .unwrap();
        }
        let refused = bash(&stub)
            .arg(krate.join("native/install.sh"))
            .arg("record")
            .arg(alias)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let held = shipped(name);
        let recorded = held.lines().next().unwrap();
        let line = std::format!(
            "install.sh: src/generated/installs/{name} records `{recorded}`, not this \
             install's `Target: x86_64-unknown-linux-gnu. Flags: -I{at}/include -include \
             rte_config.h {words} -Inative`; in a private checkout on a host that \
             regenerate.sh serves, SPDK_PKG_CONFIG_PATH={at}/lib/pkgconfig \
             crates/spdk-sys/regenerate.sh writes this install's record (the script reads \
             /usr/local/lib/pkgconfig where that variable is unset), in the place of the \
             record of that name; where that checkout holds the pins, the patch set and the \
             build inputs that this install's build recorded in \
             {at}/share/spdk-sys/build.txt, and the install measures as that file records, \
             install.sh record {at} then writes its lineage{build}\n"
        );
        assert_eq!(refused.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.ends_with(&line), "{name}: {stderr}");
        assert_eq!(
            stderr.contains("--target-arch"),
            !build.is_empty(),
            "{name}: {stderr}"
        );
        assert_eq!(
            std::fs::read_to_string(installs.join(name)).unwrap(),
            held,
            "{name}"
        );
    }
}

/// `native/install.sh record` reads the record of the prefix's own build, and no more of it than
/// the crate's build reads. Over a prefix and a foreign tree beside it whose name opens with the
/// prefix's, which each hold a record with the
/// pinned `Source` line and no metadata, so that a record that passes these checks reaches the
/// refusal of the flags query, which finds no package: the prefix's own record passes, and so does one
/// behind a `share` that is a link to a directory of the prefix; behind a `share` that is a link
/// to the foreign tree's, `record` refuses the record as one outside the resolved prefix. A
/// record of 1 MiB, the bound of the build's read, passes, and one of a byte more is refused by
/// its size, ahead of either search for its `Source` line. A `record` that read the record its
/// name leads to, or read it whole, reaches the refusal of the flags query in all five states.
#[test]
fn record_refuses_a_record_outside_the_resolved_prefix_and_one_above_the_build_s_bound() {
    const BOUND: usize = 1 << 20;
    const NEXT: &str = "pkg-config --cflags libdpdk spdk_nvme spdk_env_dpdk ended with status 1 ";
    let tree = Tree::new("install-record-own");
    let (root, foreign) = (tree.0.join("prefix"), tree.0.join("prefix-foreign"));
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    let source = std::format!("Source: SPDK {spdk} DPDK {dpdk}\n");
    for tree in [&root, &foreign] {
        std::fs::create_dir_all(tree.join("share/spdk-sys")).unwrap();
        std::fs::write(tree.join("share/spdk-sys/build.txt"), &source).unwrap();
    }
    // Whether `record` ends at `reason` and at neither of the other two refusals.
    let outside = "outside the resolved prefix".to_string();
    let above = std::format!("holds more than {BOUND} bytes");
    let refused = |reason: &str, state: &str| {
        let mut record = Command::new("bash");
        let record = record
            .arg(script())
            .arg("record")
            .arg(&root)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&record.stderr);
        let reasons = [NEXT, outside.as_str(), above.as_str()];
        let given: Vec<&str> = reasons.into_iter().filter(|r| stderr.contains(r)).collect();
        assert_eq!(record.status.code(), Some(1), "{state}: {stderr}");
        assert_eq!(given, [reason], "{state}: {stderr}");
    };
    refused(NEXT, "the prefix's own record");
    let (share, kept) = (root.join("share"), root.join("kept"));
    std::fs::rename(&share, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, &share).unwrap();
    refused(NEXT, "a link that stays under the prefix");
    std::fs::remove_file(&share).unwrap();
    std::os::unix::fs::symlink(foreign.join("share"), &share).unwrap();
    refused(&outside, "a link that leads out of the prefix");
    std::fs::remove_file(&share).unwrap();
    std::fs::rename(&kept, &share).unwrap();
    for (bytes, reason) in [(BOUND, NEXT), (BOUND + 1, above.as_str())] {
        let rest = "#".repeat(bytes - source.len() - 1);
        let record = std::format!("{source}{rest}\n");
        std::fs::write(share.join("spdk-sys/build.txt"), record).unwrap();
        refused(reason, &std::format!("a record of {bytes} bytes"));
    }
}

#[test]
fn the_openssl_patch_removes_each_standard_error_write_of_both_failure_branches_and_adds_none() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("native/patches/0003-env-dpdk-log-openssl-init-failures.patch");
    let patch = checked_text(&path);
    let body = |sign: char, header: &str| -> Vec<&str> {
        let lines = patch.lines();
        let signed = lines.filter(|line| line.starts_with(sign) && !line.starts_with(header));
        signed.map(|line| line[1..].trim()).collect()
    };
    assert_eq!(
        body('-', "---"),
        [
            r#"fprintf(stderr, "Failed to create openssl settings object\n");"#,
            "ERR_print_errors_fp(stderr);",
            r#"fprintf(stderr, "Failed to initialize OpenSSL\n");"#,
            "ERR_print_errors_fp(stderr);",
        ],
        "the lines the patch takes out of spdk_env_init"
    );
    assert_eq!(
        body('+', "+++"),
        [
            "/* Each line of OpenSSL's error queue reaches SPDK's log as one error line. */",
            "static int",
            "openssl_error_logged(const char *line, size_t len, void *ctx)",
            "{",
            "(void)ctx;",
            r#"SPDK_ERRLOG("%.*s", len > INT_MAX ? INT_MAX : (int)len, line);"#,
            "return 1;",
            "}",
            "",
            r#"SPDK_ERRLOG("Failed to create openssl settings object\n");"#,
            "ERR_print_errors_cb(openssl_error_logged, NULL);",
            r#"SPDK_ERRLOG("Failed to initialize OpenSSL\n");"#,
            "ERR_print_errors_cb(openssl_error_logged, NULL);",
        ],
        "the lines the patch adds: the callback and each branch's two log calls"
    );
}

/// The files of the driver's tree in which a patch of `directory` adds a line that opens with
/// `definition`, one entry for each such line: the path behind the last `+++ b/` header above it.
/// A patch is an entry whose name ends in `.patch` and opens with no dot, the rule by which
/// `commit_patches` of the build script and the tool `native-install` take the patch set; the
/// install applies no other entry. The scan reads bytes, so a patch that holds bytes that are no
/// UTF-8 is read as any other.
fn defining(directory: &Path, definition: &str) -> Vec<String> {
    let mut defined = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let name = entry.unwrap().file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b".") || !bytes.ends_with(b".patch") {
            continue;
        }
        let patch = checked_bytes(&directory.join(&name)).unwrap();
        let mut changed: &[u8] = b"";
        for line in patch.split(|byte| *byte == b'\n') {
            if let Some(path) = line.strip_prefix(b"+++ b/") {
                changed = path;
            } else if line.starts_with(definition.as_bytes()) {
                defined.push(String::from_utf8_lossy(changed).into_owned());
            }
        }
    }
    defined
}

/// Each mark the build reads the ENA driver's archive for is defined by a patch of the checkout:
/// over every patch of `native/patches`, one added line opens with the definition of a constant
/// of the mark's name, behind the header of the driver's file. The case reads the patches' text:
/// it compiles no C and applies no hunk. A name in the build that no patch defines would read
/// every install as one without the mark, an install built from this tree among them.
#[test]
fn one_patch_of_the_checkout_defines_each_mark_in_the_ena_driver_s_file() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/patches");
    for mark in [
        crate::metadata::ENA_STATISTICS_MARK,
        crate::metadata::ENA_PROBE_MARK,
        crate::metadata::ENA_START_MARK,
    ] {
        let definition = std::format!("+const char {mark}[] = ");
        assert_eq!(
            defining(&directory, &definition),
            ["dpdk/drivers/net/ena/ena_ethdev.c"],
            "{mark}"
        );
    }
}

/// Build checks cover the files in `CHECKED`. `CHECKED` and `MARKED_PATCHES` together list each
/// visible `.patch` file in `native/patches` exactly once. Each marked row's patch file adds a
/// definition of the row's symbol.
#[test]
fn each_patch_of_the_checkout_has_a_check_or_a_mark_that_the_build_knows() {
    use crate::metadata::{
        DOORBELL_PATCH, KEPT_CONTROLLER_PATCH, MARKED_PATCHES, METRICS_COPY_PATCH, REAP_PATCH,
        SIGBUS_CHAIN_PATCH,
    };
    const CHECKED: [&str; 8] = [
        "0001-nvme-skip-pci-uevent-listener.patch",
        "0002-ena-skip-null-queue-release.patch",
        "0003-env-dpdk-log-openssl-init-failures.patch",
        METRICS_COPY_PATCH,
        SIGBUS_CHAIN_PATCH,
        DOORBELL_PATCH,
        KEPT_CONTROLLER_PATCH,
        REAP_PATCH,
    ];
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/patches");
    let mut patches = Vec::new();
    for entry in std::fs::read_dir(&directory).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if !name.starts_with('.') && name.ends_with(".patch") {
            patches.push(name);
        }
    }
    patches.sort_unstable();
    let marked = MARKED_PATCHES.iter().map(|(patch, _, _)| *patch);
    let mut known: Vec<&str> = CHECKED.iter().copied().chain(marked).collect();
    known.sort_unstable();
    assert_eq!(
        patches, known,
        "a patch of native/patches with no check and no mark, or a name of no patch"
    );
    for (patch, _, symbol) in MARKED_PATCHES {
        let text = checked_bytes(&directory.join(patch)).unwrap();
        let forms = [
            std::format!("+const char {symbol}[] = "),
            std::format!("+{symbol}("),
        ];
        let defines = |line: &[u8]| forms.iter().any(|form| line.starts_with(form.as_bytes()));
        assert!(
            text.split(|byte| *byte == b'\n').any(defines),
            "{patch} adds no definition of {symbol}"
        );
    }
}

/// The scan of the case above counts the patches the install applies and no other entry. Beside
/// one patch that defines a name stand a copy of it under a name that opens with a dot, a copy
/// whose name ends otherwise than in `.patch`, and a patch of another file that holds bytes that
/// are no UTF-8: the scan reads the one definition. A scan that took each entry of the extension
/// `patch` would count the hidden copy as a second definition, and one that read text would stop
/// at the bytes that are none.
#[test]
fn the_scan_for_a_mark_s_definition_reads_the_patches_the_install_applies_as_bytes() {
    let tree = Tree::new("mark-scan");
    let patch = "+++ b/dpdk/driver.c\n+const char the_mark[] = \"1\";\n";
    std::fs::write(tree.0.join("0001-mark.patch"), patch).unwrap();
    std::fs::write(tree.0.join(".0001-mark.patch"), patch).unwrap();
    std::fs::write(tree.0.join("0001-mark.patch.orig"), patch).unwrap();
    std::fs::write(
        tree.0.join("0002-other.patch"),
        b"+++ b/other.c\n+\xff\xfe\n",
    )
    .unwrap();
    assert_eq!(
        defining(&tree.0, "+const char the_mark[] = "),
        ["dpdk/driver.c"]
    );
}

/// `json_strings` returns a scalar string as a singleton vector and preserves array order when reading a
/// Cargo JSON message.
#[cfg(not(spdk_sys_asan))]
fn json_strings(line: &str, member: &str) -> Vec<String> {
    let (_, rest) = line
        .split_once(&std::format!("\"{member}\":"))
        .unwrap_or_else(|| std::panic!("no member {member} in {line}"));
    let mut strings = Vec::new();
    let mut characters = rest.chars();
    let mut list = false;
    loop {
        match characters.next() {
            Some('[') => list = true,
            Some(',') if list => {}
            Some('"') => {
                let mut string = String::new();
                loop {
                    match characters.next() {
                        Some('"') => break,
                        Some('\\') => match characters.next() {
                            Some(escaped @ ('"' | '\\')) => string.push(escaped),
                            other => std::panic!("the escape {other:?} in {line}"),
                        },
                        Some(character) => string.push(character),
                        None => std::panic!("an open string in {line}"),
                    }
                }
                strings.push(string);
                if !list {
                    return strings;
                }
            }
            Some(']') if list => return strings,
            other => std::panic!("{other:?} in the member {member} of {line}"),
        }
    }
}

/// `Script` holds the output directory, link lines and link search paths that Cargo reports for this
/// crate's build script.
#[cfg(not(spdk_sys_asan))]
struct Script {
    out: PathBuf,
    libs: Vec<String>,
    paths: Vec<String>,
}

#[cfg(not(spdk_sys_asan))]
impl Script {
    /// `planned` pairs each archive of `link-plan.txt` with the file its link line names in the copies'
    /// directory.
    fn planned(&self) -> Vec<(PathBuf, PathBuf)> {
        let plan = std::fs::read_to_string(self.out.join("link-plan.txt")).unwrap();
        let planned: Vec<PathBuf> = plan
            .lines()
            .filter_map(|line| {
                let whole = line.strip_prefix("archive ");
                whole.or_else(|| line.strip_prefix("static "))
            })
            .map(PathBuf::from)
            .collect();
        let copies: Vec<&str> = plan
            .lines()
            .filter_map(|line| line.strip_prefix("copy "))
            .collect();
        // The plan lists archives from the install's lib directory.
        let named: Vec<&str> = self
            .libs
            .iter()
            .filter_map(|lib| lib.strip_prefix("static:"))
            .map(|lib| lib.split_once('=').unwrap().1)
            .filter(|name| !copies.contains(name) && *name != "spdk_sys_cpu")
            .collect();
        assert!(!planned.is_empty(), "{plan}");
        assert_eq!(planned.len(), named.len(), "{plan}{named:?}");
        let copies = self.out.join("archives");
        let copy = |name: &&str| copies.join(std::format!("lib{name}.a"));
        planned.into_iter().zip(named.iter().map(copy)).collect()
    }

    fn copy(&self, file: &str) -> PathBuf {
        let planned = self.planned();
        let named =
            |(archive, _): &(PathBuf, PathBuf)| archive.file_name() == Some(OsStr::new(file));
        planned.into_iter().find(named).unwrap().1
    }

    /// Cargo reruns a build script for a watched path whose modification time is later than that
    /// of the run's `output` file, which Cargo sets to the script's start.
    fn started(&self) -> std::time::SystemTime {
        let output = self.out.with_file_name("output");
        let started = std::fs::metadata(&output).and_then(|found| found.modified());
        started.unwrap_or_else(|error| std::panic!("{}: {error}", output.display()))
    }
}

#[cfg(not(spdk_sys_asan))]
struct Ran {
    passed: bool,
    stdout: String,
    stderr: String,
    script: Option<Script>,
}

#[cfg(not(spdk_sys_asan))]
struct Warm {
    tree: Tree,
    lib: PathBuf,
    headers: PathBuf,
    target: PathBuf,
    modules: std::ffi::OsString,
    path: std::ffi::OsString,
    rows: Option<String>,
    locale: Option<&'static str>,
}

#[cfg(not(spdk_sys_asan))]
const ONE_PATCH: &str =
    "libspdk_env_dpdk.a's member init.o defines spdk_env_init and names ERR_print_errors_fp";

/// The build requires `libspdk_env_dpdk.a` to define `sigbus_range_add`.
#[cfg(not(spdk_sys_asan))]
const CHAINED: &str = "int sigbus_range_add(void) { return 0; }\n";

#[cfg(not(spdk_sys_asan))]
fn one_patch_archive(scratch: &Path, archive: &Path) {
    let init = "void ERR_print_errors_fp(void *);\nint spdk_env_init(void *opts) { ERR_print_errors_fp(opts); return 0; }\n";
    stand_in_archive(scratch, archive, &std::format!("{init}{CHAINED}"));
}

/// `stand_in_archive` replaces `archive` with a single-member archive containing `init.o` compiled
/// from `text`. The new archive's modification time is one day after the epoch.
#[cfg(not(spdk_sys_asan))]
fn stand_in_archive(scratch: &Path, archive: &Path, text: &str) {
    use std::time::{Duration, SystemTime};
    let (source, object) = (scratch.join("init.c"), scratch.join("init.o"));
    let made = scratch.join("one-patch.a");
    std::fs::write(&source, text).unwrap();
    match std::fs::remove_file(&made) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            std::panic!("{}: {error}", made.display())
        }
        _ => {}
    }
    for (program, words) in [
        (
            "cc",
            [
                OsStr::new("-c"),
                source.as_os_str(),
                OsStr::new("-o"),
                object.as_os_str(),
            ]
            .as_slice(),
        ),
        (
            "ar",
            [OsStr::new("rcs"), made.as_os_str(), object.as_os_str()].as_slice(),
        ),
    ] {
        let made = Command::new(program).args(words).status().unwrap();
        assert!(made.success(), "{program}");
    }
    std::fs::write(archive, std::fs::read(&made).unwrap()).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400);
    let opened = std::fs::File::options().write(true).open(archive).unwrap();
    opened.set_modified(old).unwrap();
}

#[cfg(not(spdk_sys_asan))]
fn private(directory: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    let made = std::fs::DirBuilder::new().mode(0o700).create(directory);
    made.unwrap_or_else(|error| std::panic!("{}: {error}", directory.display()));
}

#[cfg(not(spdk_sys_asan))]
fn owned(file: &Path) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    let made = std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file);
    made.unwrap_or_else(|error| std::panic!("{}: {error}", file.display()))
}

#[cfg(not(spdk_sys_asan))]
fn regular(file: &Path, write: bool) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    const O_NONBLOCK: i32 = 0o4000;
    let opened = std::fs::File::options()
        .read(true)
        .write(write)
        .custom_flags(O_NONBLOCK)
        .open(file)
        .map_err(|error| std::format!("{}: {error}", file.display()))?;
    match opened.metadata() {
        Ok(found) if found.is_file() => Ok(opened),
        Ok(_) => Err(std::format!("{} is no regular file", file.display())),
        Err(error) => Err(std::format!("{}: {error}", file.display())),
    }
}

#[cfg(not(spdk_sys_asan))]
fn copied_file(file: &Path, copy: &Path) -> Result<(), String> {
    let mut source = regular(file, false)?;
    let copied = std::io::copy(&mut source, &mut owned(copy));
    copied
        .map(drop)
        .map_err(|error| std::format!("copying {}: {error}", file.display()))
}

#[cfg(not(spdk_sys_asan))]
fn copied_tree(source: &Path, copy: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let failed = |path: &Path, error: std::io::Error| std::format!("{}: {error}", path.display());
    let resolved = |path: &Path| std::fs::canonicalize(path).map_err(|error| failed(path, error));
    let parent = copy
        .parent()
        .ok_or_else(|| std::format!("{} has no parent", copy.display()))?;
    if resolved(parent)?.starts_with(resolved(source)?) {
        return Err(std::format!(
            "{} lies inside {}",
            copy.display(),
            source.display()
        ));
    }
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(copy)
        .map_err(|error| failed(copy, error))?;
    let run = |program: &str, words: &[&str], paths: &[&Path]| {
        let output = Command::new(program)
            .args(words)
            .arg("--")
            .args(paths)
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|error| std::format!("{program}: {error}"))?;
        match output.status.success() {
            true => Ok(()),
            false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
        }
    };
    let copied = run("cp", &["-RLT"], &[source, copy]);
    let owned = run("chmod", &["-R", "u+rwX,go-rwx"], &[copy]);
    copied.and(owned)
}

#[cfg(not(spdk_sys_asan))]
fn copied_metadata(pc: &OsStr, modules: &Path, from: &str, to: &str) -> Result<(), String> {
    use std::io::{Read, Write};
    for directory in std::env::split_paths(pc) {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(|error| std::format!("{}: {error}", directory.display()))?;
            let file = entry.path();
            let failed = |error: std::io::Error| std::format!("{}: {error}", file.display());
            let rewritten = modules.join(entry.file_name());
            if file.extension() != Some(OsStr::new("pc")) || rewritten.exists() {
                continue;
            }
            let mut text = String::new();
            regular(&file, false)?
                .read_to_string(&mut text)
                .map_err(failed)?;
            owned(&rewritten)
                .write_all(text.replace(from, to).as_bytes())
                .map_err(|error| std::format!("{}: {error}", rewritten.display()))?;
        }
    }
    Ok(())
}

#[cfg(not(spdk_sys_asan))]
fn led_by(headers: &Path, lead: Option<(&str, &str)>) -> Result<(), String> {
    use std::io::{Read, Seek, Write};
    let lead = lead.map(|(from, to)| (std::format!("\"{from}/"), std::format!("\"{to}/")));
    let failed = |entry: &Path, error: std::io::Error| std::format!("{}: {error}", entry.display());
    let mut directories = std::vec![headers.to_path_buf()];
    while let Some(directory) = directories.pop() {
        let entries = std::fs::read_dir(&directory).map_err(|error| failed(&directory, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| failed(&directory, error))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| failed(&path, error))?;
            if kind.is_dir() {
                directories.push(path);
                continue;
            }
            if kind.is_symlink() {
                return Err(std::format!("{} is a link", path.display()));
            }
            let mut opened = regular(&path, lead.is_some())?;
            let Some((from, to)) = &lead else {
                continue;
            };
            let mut held = Vec::new();
            opened
                .read_to_end(&mut held)
                .map_err(|error| failed(&path, error))?;
            let found = |bytes: &[u8]| {
                bytes
                    .windows(from.len())
                    .position(|at| at == from.as_bytes())
            };
            let mut written = Vec::with_capacity(held.len());
            let mut rest = held.as_slice();
            while let Some(at) = found(rest) {
                written.extend_from_slice(&rest[..at]);
                written.extend_from_slice(to.as_bytes());
                rest = &rest[at + from.len()..];
            }
            if rest.len() < held.len() {
                written.extend_from_slice(rest);
                let rewritten = opened
                    .set_len(0)
                    .and_then(|()| opened.rewind())
                    .and_then(|()| opened.write_all(&written));
                rewritten.map_err(|error| failed(&path, error))?;
            }
        }
    }
    Ok(())
}

#[cfg(not(spdk_sys_asan))]
fn copied_headers(
    includedir: &Path,
    configured: &str,
    headers: &Path,
    to: &str,
) -> Result<(), String> {
    copied_tree(includedir, headers)?;
    let record = flags_line(
        ARM,
        None,
        &flags("-I/usr/local/include", "-mcpu=neoverse-v2"),
    );
    let root = includedir
        .to_str()
        .ok_or_else(|| std::format!("{} is no UTF-8", includedir.display()))?;
    let replaced = prefixes(configured, root, &record).is_some();
    led_by(headers, replaced.then_some((configured, to)))
}

#[cfg(not(spdk_sys_asan))]
impl Warm {
    fn new(case: &str) -> Self {
        let tree = Tree::new(case);
        let root = &tree.0;
        for (name, home) in homes() {
            for kept in ["git", "registry"] {
                assert!(
                    name != "CARGO_HOME" || !root.starts_with(home.join(kept)),
                    "the case's tree {} stands under {kept} of Cargo's home, where Cargo reads no \
                     file's time for a rerun",
                    root.display()
                );
            }
        }
        let pc = install_metadata();
        let install = crate::generated_tests::install_answers();
        let (libdir, includedir) = (
            PathBuf::from(&install.libdir),
            PathBuf::from(&install.includedir),
        );
        let prefix = libdir.parent().unwrap();
        assert_eq!(
            includedir.parent(),
            Some(prefix),
            "{}",
            includedir.display()
        );
        let copy = root.join("prefix");
        let lib = copy.join(libdir.file_name().unwrap());
        private(&copy);
        private(&lib);
        for entry in std::fs::read_dir(&libdir).unwrap() {
            let file = entry.unwrap().path();
            if file.extension() == Some(OsStr::new("a")) {
                copied_file(&file, &lib.join(file.file_name().unwrap()))
                    .unwrap_or_else(|reason| std::panic!("{reason}"));
            }
        }
        let (from, to) = (prefix.to_str().unwrap(), copy.to_str().unwrap());
        let headers = copy.join(includedir.file_name().unwrap());
        copied_headers(&includedir, &install.prefix, &headers, to)
            .unwrap_or_else(|reason| std::panic!("{}: {reason}", includedir.display()));
        let modules = root.join("pkgconfig");
        private(&modules);
        copied_metadata(&pc, &modules, from, to).unwrap_or_else(|reason| std::panic!("{reason}"));
        Self {
            target: root.join("target"),
            tree,
            lib,
            headers,
            modules: modules.into_os_string(),
            path: std::env::var_os("PATH").unwrap(),
            rows: None,
            locale: None,
        }
    }

    /// The case's config file names the build directory relative to its own place, so nested
    /// build scripts write under the case's `target` whatever build directory the caller
    /// configures, and Cargo treats the case's path as literal text. `digest` is the value of
    /// `SPDK_SYS_ARCHIVES`, and `None` starts Cargo with the variable unset.
    fn cargo<'d>(
        &self,
        words: &[&str],
        digest: impl Into<Option<&'d str>>,
        searched: Option<&Path>,
    ) -> Ran {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let target = &self.target;
        let base = target.parent().unwrap().join(".cargo");
        let config = base.join("config.toml");
        if !config.is_file() {
            private(&base);
            let name = target.file_name().unwrap().to_str().unwrap();
            let text = std::format!("[build]\nbuild-dir = \"{name}\"\n");
            std::io::Write::write_all(&mut owned(&config), text.as_bytes()).unwrap();
        }
        let mut command = Command::new(cargo);
        command
            .args(words)
            .args(["--locked", "--offline", "-p", "spdk-sys"])
            .arg("--message-format=json-render-diagnostics")
            .arg("--config")
            .arg(&config)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("CARGO_TARGET_DIR", target)
            .env("CARGO_BUILD_BUILD_DIR", self.tree.0.join("caller-build"))
            .env("SPDK_PKG_CONFIG_PATH", &self.modules)
            .env("PATH", &self.path)
            .env_remove("SPDK_SYS_ARCHIVES")
            .env_remove("SPDK_SYS_ARCHIVE_ROWS")
            .env_remove("SPDK_SYS_BINDINGS_ONLY");
        if let Some(digest) = digest.into() {
            command.env("SPDK_SYS_ARCHIVES", digest);
        }
        if let Some(rows) = &self.rows {
            command.env("SPDK_SYS_ARCHIVE_ROWS", rows);
        }
        if let Some(locale) = self.locale {
            command.env("LC_ALL", locale);
        }
        for (name, _) in std::env::vars_os() {
            let bytes = name.as_encoded_bytes();
            let runner = bytes
                .strip_prefix(b"CARGO_TARGET_")
                .and_then(|rest| rest.strip_suffix(b"_RUNNER"));
            if runner.is_some_and(|triple| !triple.is_empty()) || bytes.starts_with(b"PEAK_RSS_") {
                command.env_remove(&name);
            }
        }
        if let Some(searched) = searched {
            let inherited = match std::env::var("CARGO_ENCODED_RUSTFLAGS") {
                Ok(encoded) => encoded.split('\x1f').map(String::from).collect(),
                Err(_) => std::env::var("RUSTFLAGS").map_or_else(
                    |_| Vec::new(),
                    |flags| flags.split_whitespace().map(String::from).collect(),
                ),
            };
            let flags: Vec<String> = inherited
                .into_iter()
                .filter(|flag: &String| !flag.is_empty())
                .chain([
                    "-L".to_string(),
                    std::format!("native={}", searched.display()),
                ])
                .collect();
            command
                .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
                .env_remove("RUSTFLAGS");
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let scripts: Vec<&str> = stdout
            .lines()
            .filter(|line| line.contains(r#""reason":"build-script-executed""#))
            .collect();
        assert!(scripts.len() <= 1, "{stdout}");
        let script = scripts.first().map(|line| Script {
            out: PathBuf::from(json_strings(line, "out_dir").remove(0)),
            libs: json_strings(line, "linked_libs"),
            paths: json_strings(line, "linked_paths"),
        });
        if let Some(script) = &script {
            assert!(
                script.out.starts_with(target),
                "the build script wrote {}, outside this case's {}",
                script.out.display(),
                target.display()
            );
        }
        Ran {
            passed: output.status.success(),
            stdout: stdout.into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            script,
        }
    }

    fn built(&self) -> Script {
        let built = self.cargo(&["build"], "measured", None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        built.script.expect("Cargo reports the build script's run")
    }

    fn one_patch(&self) {
        one_patch_archive(&self.tree.0, &self.lib.join("libspdk_env_dpdk.a"));
    }

    /// Names `libraries`, link words of a case's own, ahead of the system libraries that the
    /// copied metadata of SPDK's system libraries names.
    fn links(&self, libraries: &str) {
        let syslibs = Path::new(&self.modules).join("spdk_syslibs.pc");
        let named = std::fs::read_to_string(&syslibs).unwrap();
        let private = std::format!("Libs.private: {libraries}");
        let row = named.replacen("Libs.private:", &private, 1);
        assert_ne!(row, named, "{named}");
        std::fs::write(&syslibs, row).unwrap();
    }
}

#[cfg(not(spdk_sys_asan))]
fn inode(file: &Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let entry = std::fs::metadata(file).unwrap_or_else(|e| std::panic!("{}: {e}", file.display()));
    (entry.dev(), entry.ino())
}

#[cfg(not(spdk_sys_asan))]
type Sample = (PathBuf, Vec<u8>, (u64, u64), [i64; 4]);

#[cfg(not(spdk_sys_asan))]
fn sampled(file: &Path) -> Sample {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let read = || {
        let mut opened = std::fs::File::open(file)?;
        let found = opened.metadata()?;
        let mut bytes = Vec::new();
        match found.is_dir() {
            true => bytes = entries(file).join(OsStr::new("\n")).into_encoded_bytes(),
            false => drop(opened.read_to_end(&mut bytes)?),
        }
        let times = [
            found.mtime(),
            found.mtime_nsec(),
            found.ctime(),
            found.ctime_nsec(),
        ];
        Ok((bytes, (found.dev(), found.ino()), times))
    };
    let (bytes, inode, times) =
        read().unwrap_or_else(|e: std::io::Error| std::panic!("{}: {e}", file.display()));
    (file.to_path_buf(), bytes, inode, times)
}

#[cfg(not(spdk_sys_asan))]
fn standing(script: &Script) -> Vec<Sample> {
    let copies = script.planned().into_iter().map(|(_, copy)| copy);
    [
        script.out.join("link-plan.txt"),
        script.out.join("archives"),
    ]
    .into_iter()
    .chain(copies)
    .map(|file| sampled(&file))
    .collect()
}

#[cfg(not(spdk_sys_asan))]
fn resampled(stood: &[Sample]) -> Vec<Sample> {
    stood.iter().map(|(file, ..)| sampled(file)).collect()
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_warm_target_directory_links_the_checked_archives_until_a_changed_digest_reruns_the_checks() {
    use std::os::unix::fs::MetadataExt;
    let warm = Warm::new("warm-archives");
    let script = warm.built();
    let copies = script.out.join("archives");
    assert_eq!(
        script.paths,
        [
            std::format!("native={}", copies.display()),
            std::format!("native={}", script.out.display()),
            std::format!("native={}", warm.lib.display())
        ],
        "the link searches the copies' directory, the shim's and then the install's libdir"
    );
    for (archive, copy) in script.planned() {
        let installed = std::fs::read(&archive).unwrap();
        let copied = std::fs::read(&copy).ok();
        assert!(
            copied.as_ref() == Some(&installed),
            "{} is no copy of {}",
            copy.display(),
            archive.display()
        );
        let (installed, copied) = (
            std::fs::metadata(&archive).unwrap(),
            std::fs::metadata(&copy).unwrap(),
        );
        assert_ne!(
            (installed.dev(), installed.ino()),
            (copied.dev(), copied.ino()),
            "{} is a link to {}",
            copy.display(),
            archive.display()
        );
        assert_eq!(
            copied.mode() & 0o7777,
            installed.mode() & 0o7777,
            "{} has other permissions than {}",
            copy.display(),
            archive.display()
        );
        let named = warm.lib.join(copy.file_name().unwrap());
        assert!(
            !named.exists(),
            "the install holds {}, a file of the link line's name",
            named.display()
        );
    }
    warm.one_patch();
    let plan = script.out.join("link-plan.txt");
    let published = inode(&plan);
    let again = warm.cargo(&["build"], "measured", None);
    assert!(
        again.passed,
        "the same digest reruns no check:\n{}",
        again.stderr
    );
    assert_eq!(
        inode(&plan),
        published,
        "the older archive reran the build script:\n{}",
        again.stderr
    );
    let linked = warm.cargo(&["test", "--lib", "--no-run"], "measured", None);
    assert!(
        linked.passed,
        "a link behind the restored archive reads it:\n{}",
        linked.stderr
    );
    let refused = warm.cargo(&["build"], "measured-again", None);
    assert!(
        !refused.passed,
        "a changed digest admits the replaced archive:\n{}",
        refused.stderr
    );
    assert!(refused.stderr.contains(ONE_PATCH), "{}", refused.stderr);
}

/// The build script rejects an install when its header digest differs from the digest in its
/// record, and its refusal names a digest other than the record's. The header digest covers
/// `spdk/keyring.h`, which `spdk/nvme.h` includes. The refusal is the text of
/// `native/refusal.rs`: it names the record the install selected, sends the builder to
/// `rte_build_config.h` and to the build's detections, and gives both routes on, the first
/// with the options the record's line shows. The case is compiled for an install of no
/// sanitizer and runs over the install of its host, so it sees the sentence on the portable
/// build where that install selected the plain native x86-64 record and its absence for every
/// other record; `refusal_tests.rs` holds the text for each record, the sanitized ones among
/// them. A build script that printed a text of its own fails the case at the routes.
#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_script_refuses_an_install_whose_headers_differ_from_its_record_s() {
    use std::io::Write;
    use std::time::Duration;
    let included = "spdk/keyring.h";
    let native = Path::new(env!("CARGO_MANIFEST_DIR")).join("native");
    for source in ["bindings.h", "shim.h"] {
        let text = std::fs::read_to_string(native.join(source)).unwrap();
        assert!(!text.contains(included), "{source} names {included}");
    }
    let (recorded, _) = crate::generated_tests::selected_digests();
    for (case, changed) in [
        ("warm-headers", "rte_build_config.h"),
        ("warm-included", included),
    ] {
        let warm = Warm::new(case);
        let script = warm.built();
        let stood = standing(&script);
        let header = warm.headers.join(changed);
        let mut opened = std::fs::File::options().append(true).open(&header).unwrap();
        opened
            .write_all(b"#define KESTRIKE_STAND_IN_DEFINE 1\n")
            .unwrap();
        opened
            .set_modified(script.started() + Duration::from_secs(1))
            .unwrap();
        drop(opened);
        let refused = warm.cargo(&["build"], "measured", None);
        assert!(
            !refused.passed,
            "{changed} with a further define builds:\n{}",
            refused.stderr
        );
        let named = refused
            .stderr
            .split_once("the installed headers (digest ")
            .and_then(|(_, rest)| rest.split_once(") differ from the ones "))
            .map(|(digest, _)| digest);
        assert!(
            named.is_some_and(|digest| digest.len() == recorded.len() && digest != recorded),
            "{changed}: the refusal names no digest other than the record's {recorded}:\n{}",
            refused.stderr
        );
        assert!(
            resampled(&stood) == stood,
            "{changed}: the refused run wrote a checked copy or the link plan"
        );
        let record = Path::new(env!("SPDK_SYS_INSTALL")).file_name().unwrap();
        let record = record.to_str().unwrap();
        let options = match record == PORTABLE {
            true => " --target-arch=x86-64-v2",
            false => "",
        };
        let routes = std::format!(
            ") differ from the ones src/generated/installs/{record}{}",
            crate::refusal_tests::routes(record, options)
        );
        assert!(refused.stderr.contains(&routes), "{}", refused.stderr);
        let portable = ". On x86-64 the headers of a -march=native install hold what its build";
        assert_eq!(
            refused.stderr.contains(portable),
            record == NATIVE,
            "{changed}: {}",
            refused.stderr
        );
    }
}

/// A copy of the install under a second prefix whose metadata names another library directory
/// for `spdk_nvme` is refused by the module link check's line. `pkg-config` adds to a module's
/// search paths those of the modules it requires, so the changed file requires none. The same
/// copy with the file as copied builds: the script names the install record that the crate's own
/// build selected, and its pins line holds that record's header digest.
#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_script_accepts_the_install_under_a_second_prefix_and_refuses_a_module_that_links_elsewhere()
 {
    let warm = Warm::new("module-elsewhere");
    let module = Path::new(&warm.modules).join("spdk_nvme.pc");
    let copied = std::fs::read_to_string(&module).unwrap();
    let (lib, elsewhere) = (warm.lib.to_str().unwrap(), warm.tree.0.join("elsewhere"));
    let turned: String = copied
        .replace(lib, elsewhere.to_str().unwrap())
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("Requires:"))
        .collect();
    std::fs::write(&module, turned).unwrap();
    let refused = warm.cargo(&["build"], None::<&str>, None);
    let refusal = std::format!("spdk_nvme does not link from libdpdk's libdir {lib}\n");
    assert!(
        !refused.passed && refused.stderr.contains(&refusal),
        "spdk_nvme links from {} alone:\n{}",
        elsewhere.display(),
        refused.stderr
    );
    std::fs::write(&module, copied).unwrap();
    let built = warm.cargo(&["build"], None::<&str>, None);
    assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
    let lines = built.script.unwrap().out.with_file_name("output");
    let lines = std::fs::read_to_string(lines).unwrap();
    let handed = |variable: &str| {
        let lead = std::format!("cargo::rustc-env={variable}=");
        lines.lines().find_map(|line| line.strip_prefix(&lead))
    };
    assert_eq!(
        handed("SPDK_SYS_INSTALL"),
        Some(env!("SPDK_SYS_INSTALL")),
        "the copy's build selects another record than the crate's own"
    );
    let (recorded, _) = crate::generated_tests::selected_digests();
    let recorded = std::format!(" header digest {recorded}, ");
    assert!(
        handed("SPDK_SYS_PINS").is_some_and(|pins| pins.contains(&recorded)),
        "the copy's build hands Cargo no pins line with{recorded}among:\n{lines}"
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_target_directory_under_a_name_of_a_build_directory_template_holds_the_build_script_s_output() {
    let mut warm = Warm::new("target-template");
    let braces = warm.tree.0.join("{workspace-path-hash}");
    private(&braces);
    warm.target = braces.join("target");
    let script = warm.built();
    assert!(
        script.out.starts_with(&warm.target),
        "{}",
        script.out.display()
    );
    assert_eq!(
        entries(&warm.tree.0),
        ["pkgconfig", "prefix", "{workspace-path-hash}"],
        "the nested build made a directory beside the case's own"
    );
    assert_eq!(entries(&braces), [".cargo", "target"]);
}

#[cfg(not(spdk_sys_asan))]
struct Removable<'a>(&'a [PathBuf]);

#[cfg(not(spdk_sys_asan))]
impl Drop for Removable<'_> {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for entry in self.0 {
            let _ = std::fs::set_permissions(entry, std::fs::Permissions::from_mode(0o700));
        }
    }
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_copy_of_an_install_refuses_a_destination_that_stands_or_lies_in_its_source() {
    let tree = Tree::new("warm-destination");
    let root = tree.0.clone();
    let installed = root.join("installed/include");
    let inner = installed.join("generic");
    let header = inner.join("own.h");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(&header, "int own;\n").unwrap();
    let occupied = root.join("occupied");
    std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("kept.h"), "int kept;\n").unwrap();
    std::os::unix::fs::symlink("nowhere", root.join("dangling")).unwrap();
    let held = [installed.clone(), inner.clone(), header.clone()];
    let removable = Removable(&held);
    // Mode `0o755` gives the owner permission to create `inner/copy`.
    // The containment check of `copied_tree` refuses that destination ahead of `mkdir`.
    for (entry, mode) in held.iter().zip([0o555, 0o755, 0o444]).rev() {
        set_mode(entry, mode);
    }
    let stood = || {
        (
            held.each_ref().map(|entry| mode_of(entry)),
            std::fs::read_to_string(&header).unwrap(),
            [&installed, &inner, &occupied].map(|directory| entries(directory)),
            mode_of(&occupied),
        )
    };
    let before = stood();
    for (case, copy) in [
        ("the source itself", installed.clone()),
        ("a directory that stands", occupied.clone()),
        ("a link to nothing", root.join("dangling")),
        ("a name inside the source", inner.join("copy")),
    ] {
        let refused = copied_tree(&installed, &copy);
        assert!(refused.is_err(), "{case}: the copy passed");
        assert_eq!(stood(), before, "{case}: behind the refusal");
    }
    drop(removable);
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_copy_of_an_install_s_metadata_refuses_a_fifo_within_its_time_limit() {
    let tree = Tree::new("warm-metadata");
    let (source, modules) = (tree.0.join("source"), tree.0.join("modules"));
    private(&source);
    private(&modules);
    std::fs::write(source.join("libdpdk.pc"), "prefix=/opt/installed\n").unwrap();
    let fifo = source.join("unused.pc");
    let made = Command::new("mkfifo").arg(&fifo).status();
    assert!(made.unwrap().success(), "mkfifo");
    let (sent, received) = std::sync::mpsc::channel();
    let (pc, copies) = (source.clone().into_os_string(), modules.clone());
    std::thread::spawn(move || sent.send(copied_metadata(&pc, &copies, "/opt/installed", "/copy")));
    let copied = received.recv_timeout(std::time::Duration::from_secs(30));
    let refused = copied.expect("the copy of the metadata returns within 30 seconds");
    let named = std::format!("{} is no regular file", fifo.display());
    assert_eq!(refused, Err(named));
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_case_writes_and_removes_its_copy_of_headers_installed_without_a_write_bit() {
    let tree = Tree::new("warm-read-only");
    let root = tree.0.clone();
    let prefix = root.join("installed");
    let installed = prefix.join("include");
    let inner = installed.join("generic");
    let header = inner.join("rte_build_config.h");
    std::fs::create_dir_all(&inner).unwrap();
    let own = prefix.to_str().unwrap();
    let text = std::format!(
        "#define PMD_PATH \"{own}/lib/pmds\"\n#define OTHER_PATH \"/usr/lib/other\"\n"
    );
    std::fs::write(&header, &text).unwrap();
    let entries = [installed.clone(), inner, header];
    let removable = Removable(&entries);
    let modes = [0o555, 0o555, 0o444];
    for (entry, mode) in entries.iter().zip(modes).rev() {
        set_mode(entry, mode);
    }
    let led = text.replace(&std::format!("\"{own}/"), "\"/copy/");
    assert_ne!(led, text);
    for (case, configured, held) in [("led", own, &led), ("raw", "/usr", &text)] {
        let copy = root.join(case);
        copied_headers(&installed, configured, &copy, "/copy")
            .unwrap_or_else(|reason| std::panic!("{case}: {reason}"));
        let copied = copy.join("generic/rte_build_config.h");
        assert_eq!(
            [&copy, &copy.join("generic"), &copied].map(|entry| mode_of(entry)),
            [0o700, 0o700, 0o600],
            "{case}"
        );
        let appended = std::fs::File::options().append(true).open(&copied);
        assert!(appended.is_ok(), "{case}: {appended:?}");
        drop(appended);
        assert_eq!(&std::fs::read_to_string(&copied).unwrap(), held, "{case}");
        assert_eq!(
            std::fs::read_to_string(&entries[2]).unwrap(),
            text,
            "{case}: the installed header behind the copy"
        );
        assert_eq!(
            entries.each_ref().map(|entry| mode_of(entry)),
            modes,
            "{case}: the install's modes behind the copy"
        );
    }
    drop(removable);
    drop(tree);
    let removed = std::fs::symlink_metadata(&root).map(drop);
    assert_eq!(
        removed.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound),
        "{} stands",
        root.display()
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_copy_of_an_install_refuses_a_loop_an_output_in_its_source_and_an_entry_that_is_no_file() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("warm-refused");
    let root = tree.0.clone();
    type Plant<'p> = &'p dyn Fn(&Path);
    let rows: [(&str, Plant<'_>); 4] = [
        ("a link to an ancestor", &|inner| {
            symlink("..", inner.join("up")).unwrap()
        }),
        ("a link to a device", &|inner| {
            symlink("/dev/zero", inner.join("zero.h")).unwrap()
        }),
        ("a FIFO", &|inner| {
            let made = Command::new("mkfifo").arg(inner.join("fifo.h")).status();
            assert!(made.unwrap().success(), "mkfifo");
        }),
        ("a link to nothing", &|inner| {
            symlink("nowhere", inner.join("dangling.h")).unwrap()
        }),
    ];
    for (at, (case, plant)) in rows.into_iter().enumerate() {
        let installed = root.join(std::format!("installed-{at}/include"));
        let inner = installed.join("generic");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("own.h"), "int own;\n").unwrap();
        plant(&inner);
        let copy = root.join(std::format!("copy-{at}"));
        let refused = copied_headers(&installed, "/usr", &copy, "/copy");
        assert!(refused.is_err(), "{case}: the copy passed");
    }
    let installed = root.join("installed-0/include");
    std::fs::remove_file(installed.join("generic/up")).unwrap();
    let inside = copied_headers(&installed, "/usr", &installed.join("generic/copy"), "/copy");
    assert!(inside.is_err(), "a copy inside its source passed");
    assert_eq!(
        entries(&installed.join("generic")),
        ["own.h"],
        "the refused copy inside its source made an entry there"
    );
    let whole = copied_headers(&installed, "/usr", &root.join("whole"), "/copy");
    assert_eq!(
        whole,
        Ok(()),
        "the same tree without the link and outside itself"
    );
    for (case, entry) in [
        ("a link to a device", "installed-1/include/generic/zero.h"),
        ("a FIFO", "installed-2/include/generic/fifo.h"),
    ] {
        let refused = copied_file(
            &root.join(entry),
            &root.join(std::format!("archive-{case}")),
        );
        let named = std::format!("{} is no regular file", root.join(entry).display());
        assert_eq!(refused, Err(named), "{case}");
    }
    drop(tree);
    let removed = std::fs::symlink_metadata(&root).map(drop);
    assert_eq!(
        removed.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound),
        "{} stands",
        root.display()
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_list_of_metadata_directories_reruns_no_check_while_each_stands_unchanged() {
    let mut warm = Warm::new("metadata-list");
    let behind = warm.tree.0.join("pkgconfig-behind");
    std::fs::create_dir(&behind).unwrap();
    warm.modules = std::env::join_paths([PathBuf::from(&warm.modules), behind.clone()]).unwrap();
    let plan = warm.built().out.join("link-plan.txt");
    let published = inode(&plan);
    let again = warm.cargo(&["build"], "measured", None);
    assert!(again.passed, "{}", again.stderr);
    assert_eq!(
        inode(&plan),
        published,
        "a list of two metadata directories reran the build script:\n{}",
        again.stderr
    );
    std::fs::write(behind.join("added.pc"), "").unwrap();
    let changed = warm.cargo(&["build"], "measured", None);
    assert!(changed.passed, "{}", changed.stderr);
    assert_ne!(
        inode(&plan),
        published,
        "an entry added to the list's second directory reran no check:\n{}",
        changed.stderr
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_link_behind_a_missing_copy_reruns_the_checks_on_the_install_s_archive() {
    let warm = Warm::new("missing-copy");
    let copy = warm.built().copy("libspdk_env_dpdk.a");
    warm.one_patch();
    std::fs::remove_file(&copy).unwrap();
    let linked = warm.cargo(&["test", "--lib", "--no-run"], "measured", None);
    assert!(
        !linked.passed && linked.stderr.contains(ONE_PATCH),
        "a link behind the missing {} ran no check on the install's archive:\n{}",
        copy.display(),
        linked.stderr
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_link_reads_the_checked_copy_behind_an_earlier_search_path_that_holds_the_archive_s_name() {
    let warm = Warm::new("earlier-search-path");
    let searched = warm.tree.0.join("searched");
    std::fs::create_dir(&searched).unwrap();
    let archive = searched.join("libspdk_env_dpdk.a");
    one_patch_archive(&warm.tree.0, &archive);
    let linked = warm.cargo(&["test", "--lib", "--no-run"], "measured", Some(&searched));
    assert!(
        linked.passed,
        "the link read {}, which defines spdk_env_init and sigbus_range_add alone and which no \
         check read:\n{}",
        archive.display(),
        linked.stderr
    );
}

/// A bundled archive that the install's metadata names twice by its path is staged once, and
/// the script's run passes with both of its link lines. Over a copy of the host's install whose
/// metadata names one archive of the case's own twice, by its path in the copy's `lib`: Cargo
/// reports the script's run, whose link lines name that archive twice, both by one link name,
/// and one file of the archive's bytes stands in the copies' directory under that name. A build
/// script that copied each planned name as often as the plan holds it fails at the second copy,
/// which is made exclusively, and Cargo reports no run of it. The case asks nothing of the
/// build behind the script: the compiler refuses a library that its command line names twice
/// with a modifier, whatever the script staged.
#[cfg(not(spdk_sys_asan))]
#[test]
fn a_bundled_archive_that_the_metadata_names_twice_is_staged_once() {
    let warm = Warm::new("bundled-twice");
    let archive = warm.lib.join("libkestrike_twice_row.a");
    archive_of(&warm.tree.0, &archive, "kestrike_twice_row", "rcs");
    let named = archive.to_str().unwrap();
    warm.links(&std::format!("{named} {named}"));
    let built = warm.cargo(&["build"], "measured", None);
    let script = built
        .script
        .unwrap_or_else(|| std::panic!("{}", built.stderr));
    let own = |lib: &&String| lib.contains("kestrike_twice_row");
    let own: Vec<&String> = script.libs.iter().filter(own).collect();
    assert_eq!(own.len(), 2, "{:?}", script.libs);
    assert_eq!(own[0], own[1], "the two lines name two files");
    let copy = own[0].split_once('=').unwrap().1;
    let copy = script.out.join(std::format!("archives/lib{copy}.a"));
    assert_eq!(std::fs::read(&copy).ok(), std::fs::read(&archive).ok());
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_build_refuses_an_install_whose_environment_archive_defines_no_sigbus_range_add() {
    let warm = Warm::new("unchained-sigbus");
    let archive = warm.lib.join("libspdk_env_dpdk.a");
    let prefix = warm.lib.parent().unwrap().display().to_string();
    let logged = "int spdk_env_init(void *opts) { return opts ? 0 : 1; }\n";
    stand_in_archive(&warm.tree.0, &archive, logged);
    let refused = warm.cargo(&["build"], "measured", None);
    let line = std::format!(
        "{} defines no sigbus_range_add, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/0005-env-dpdk-chain-sigbus-outside-mapped-bars.patch and \
         its SIGBUS handler returns to a fault outside every mapped BAR; \
         build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than {prefix}, absent or an empty \
         directory, since the script overwrites no prefix that is not empty, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused install's \
         own build that names no destination, --enable-asan and --target-arch where it took them, \
         since a build without them gives an install of another kind; the destination goes as the \
         positional PREFIX alone\n",
        archive.display()
    );
    assert!(
        !refused.passed && refused.stderr.contains(&line),
        "the build of an archive that defines no sigbus_range_add ended with no `{line}`:\n{}",
        refused.stderr
    );
    stand_in_archive(&warm.tree.0, &archive, &std::format!("{logged}{CHAINED}"));
    let admitted = warm.cargo(&["build"], "measured", None);
    assert!(
        admitted.passed,
        "the build refused the same archive with sigbus_range_add defined:\n{}",
        admitted.stderr
    );
}

#[test]
fn the_patch_the_sigbus_check_names_alone_defines_sigbus_range_add() {
    let patches = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/patches");
    let mut defining = Vec::new();
    for entry in std::fs::read_dir(&patches).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let patch = checked_text(&patches.join(&name));
        let (_, handler) = patch
            .split_once("\n+++ b/lib/env_dpdk/sigbus_handler.c\n")
            .unwrap_or_default();
        if handler.contains("\n+int\n+sigbus_range_add(const void *addr, size_t len)\n+{\n") {
            defining.push(name);
        }
    }
    assert_eq!(defining, [crate::metadata::SIGBUS_CHAIN_PATCH]);
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_build_refuses_an_install_whose_nvme_archive_calls_the_doorbell_buffer_config_sender() {
    let warm = Warm::new("doorbell-request");
    let archive = warm.lib.join("libspdk_nvme.a");
    let prefix = warm.lib.parent().unwrap().display().to_string();
    let driver = "int nvme_ctrlr_cmd_doorbell_buffer_config(void);\n\
                  int nvme_driver_init(void) { return 0; }\n\
                  unsigned long spdk_nvme_kept_ctrlr_count(void) { return 0; }\n\
                  int spdk_nvme_qpair_reap_completions(void) { return 0; }\n";
    let caller = "int attach(void) { return nvme_ctrlr_cmd_doorbell_buffer_config(); }\n";
    let sender = "int nvme_ctrlr_cmd_doorbell_buffer_config(void) { return 0; }\n";
    stand_in_archive(&warm.tree.0, &archive, &std::format!("{driver}{caller}"));
    let refused = warm.cargo(&["build"], "measured", None);
    let line = std::format!(
        "{} calls nvme_ctrlr_cmd_doorbell_buffer_config, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/0006-nvme-ask-for-no-doorbell-buffers.patch and its \
         attach gives a controller that offers Doorbell Buffer Config two pages that a disconnect \
         or a detach frees while the controller is enabled; \
         build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than {prefix}, absent or an empty \
         directory, since the script overwrites no prefix that is not empty, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused install's \
         own build that names no destination, --enable-asan and --target-arch where it took them, \
         since a build without them gives an install of another kind; the destination goes as the \
         positional PREFIX alone\n",
        archive.display()
    );
    assert!(
        !refused.passed && refused.stderr.contains(&line),
        "the build of an archive that calls the sender ended with no `{line}`:\n{}",
        refused.stderr
    );
    let merged = "static int nvme_ctrlr_set_doorbell_buffer_config_done(void) { return 0; }\n\
                  int nvme_ctrlr_cmd_doorbell_buffer_config(void) {\n\
                  return nvme_ctrlr_set_doorbell_buffer_config_done();\n}\n";
    stand_in_archive(&warm.tree.0, &archive, &std::format!("{driver}{merged}"));
    let refused = warm.cargo(&["build"], "measured", None);
    let line = line.replacen(
        "calls nvme_ctrlr_cmd_doorbell_buffer_config",
        "defines nvme_ctrlr_set_doorbell_buffer_config_done",
        1,
    );
    assert!(
        !refused.passed && refused.stderr.contains(&line),
        "the build of an archive whose one member holds the sender and the request's callback \
         ended with no `{line}`:\n{}",
        refused.stderr
    );
    stand_in_archive(&warm.tree.0, &archive, &std::format!("{driver}{sender}"));
    let admitted = warm.cargo(&["build"], "measured", None);
    assert!(
        admitted.passed,
        "the build refused an archive that defines the sender and calls it nowhere:\n{}",
        admitted.stderr
    );
}

#[test]
fn the_patch_the_doorbell_check_names_alone_removes_the_call_of_the_sender() {
    let patches = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/patches");
    let mut removing = Vec::new();
    for entry in std::fs::read_dir(&patches).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let patch = checked_text(&patches.join(&name));
        let (_, controller) = patch
            .split_once("\n+++ b/lib/nvme/nvme_ctrlr.c\n")
            .unwrap_or_default();
        if controller
            .contains("\n-\trc = nvme_ctrlr_cmd_doorbell_buffer_config(ctrlr, prp1, prp2,\n")
        {
            removing.push(name);
        }
    }
    assert_eq!(removing, [crate::metadata::DOORBELL_PATCH]);
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_build_refuses_an_install_whose_nvme_archive_defines_no_kept_controller_count() {
    let warm = Warm::new("kept-controllers");
    let archive = warm.lib.join("libspdk_nvme.a");
    let prefix = warm.lib.parent().unwrap().display().to_string();
    let driver = "int nvme_driver_init(void) { return 0; }\n\
                  int nvme_ctrlr_cmd_doorbell_buffer_config(void) { return 0; }\n\
                  int spdk_nvme_qpair_reap_completions(void) { return 0; }\n";
    stand_in_archive(&warm.tree.0, &archive, driver);
    let refused = warm.cargo(&["build"], "measured", None);
    let line = std::format!(
        "{} defines no spdk_nvme_kept_ctrlr_count, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/0007-nvme-keep-what-a-controller-holds.patch and a \
         connect that fails frees its admin queue rings while the controller is enabled; \
         build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than {prefix}, absent or an empty \
         directory, since the script overwrites no prefix that is not empty, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused install's \
         own build that names no destination, --enable-asan and --target-arch where it took them, \
         since a build without them gives an install of another kind; the destination goes as the \
         positional PREFIX alone\n",
        archive.display()
    );
    assert!(
        !refused.passed && refused.stderr.contains(&line),
        "the build of an archive that defines no spdk_nvme_kept_ctrlr_count ended with no \
         `{line}`:\n{}",
        refused.stderr
    );
    let counted = "unsigned long spdk_nvme_kept_ctrlr_count(void) { return 0; }\n";
    stand_in_archive(&warm.tree.0, &archive, &std::format!("{driver}{counted}"));
    let admitted = warm.cargo(&["build"], "measured", None);
    assert!(
        admitted.passed,
        "the build refused the same archive with spdk_nvme_kept_ctrlr_count defined:\n{}",
        admitted.stderr
    );
}

#[test]
fn the_patch_the_kept_controller_check_names_alone_defines_the_count() {
    let patches = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/patches");
    let mut defining = Vec::new();
    for entry in std::fs::read_dir(&patches).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let patch = checked_text(&patches.join(&name));
        let (_, controller) = patch
            .split_once("\n+++ b/lib/nvme/nvme_ctrlr.c\n")
            .unwrap_or_default();
        if controller.contains("\n+uint64_t\n+spdk_nvme_kept_ctrlr_count(void)\n+{\n") {
            defining.push(name);
        }
    }
    assert_eq!(defining, [crate::metadata::KEPT_CONTROLLER_PATCH]);
    let declared = include_str!("lib.rs");
    assert!(
        declared.contains("\n    pub safe fn spdk_nvme_kept_ctrlr_count() -> u64;\n"),
        "the crate declares the count as the patch defines it, with no argument and a 64-bit result"
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_build_refuses_an_install_whose_nvme_archive_defines_no_reaping_poll() {
    let warm = Warm::new("reaping-poll");
    let archive = warm.lib.join("libspdk_nvme.a");
    let prefix = warm.lib.parent().unwrap().display().to_string();
    let driver = "int nvme_driver_init(void) { return 0; }\n\
                  int nvme_ctrlr_cmd_doorbell_buffer_config(void) { return 0; }\n\
                  unsigned long spdk_nvme_kept_ctrlr_count(void) { return 0; }\n";
    stand_in_archive(&warm.tree.0, &archive, driver);
    let refused = warm.cargo(&["build"], "measured", None);
    let line = std::format!(
        "{} defines no spdk_nvme_qpair_reap_completions, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/0012-nvme-reap-completions-with-no-submission-doorbell.patch \
         and the completion poll that leaves delayed submissions unrung; \
         build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than {prefix}, absent or an empty \
         directory, since the script overwrites no prefix that is not empty, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused install's \
         own build that names no destination, --enable-asan and --target-arch where it took them, \
         since a build without them gives an install of another kind; the destination goes as the \
         positional PREFIX alone\n",
        archive.display()
    );
    assert!(
        !refused.passed && refused.stderr.contains(&line),
        "the build of an archive that defines no spdk_nvme_qpair_reap_completions ended with no \
         `{line}`:\n{}",
        refused.stderr
    );
    let reaping = "int spdk_nvme_qpair_reap_completions(void) { return 0; }\n";
    stand_in_archive(&warm.tree.0, &archive, &std::format!("{driver}{reaping}"));
    let admitted = warm.cargo(&["build"], "measured", None);
    assert!(
        admitted.passed,
        "the build refused the same archive with spdk_nvme_qpair_reap_completions defined:\n{}",
        admitted.stderr
    );
}

#[test]
fn the_patch_the_reap_check_names_alone_defines_the_reaping_poll() {
    let patches = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/patches");
    let mut defining = Vec::new();
    for entry in std::fs::read_dir(&patches).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let patch = checked_text(&patches.join(&name));
        let (_, qpair) = patch
            .split_once("\n+++ b/lib/nvme/nvme_qpair.c\n")
            .unwrap_or_default();
        if qpair.contains(
            "\n+int32_t\n+spdk_nvme_qpair_reap_completions(struct spdk_nvme_qpair *qpair, \
             uint32_t max_completions)\n+{\n",
        ) {
            defining.push(name);
        }
    }
    assert_eq!(defining, [crate::metadata::REAP_PATCH]);
    let declared = include_str!("lib.rs");
    assert!(
        declared.contains(
            "\n    pub fn spdk_nvme_qpair_reap_completions(\n        qpair: *mut spdk_nvme_qpair,\n        \
             max_completions: u32,\n    ) -> i32;\n"
        ),
        "the crate declares the poll as the patch defines it, with the queue pair, a 32-bit count and a \
         32-bit result"
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_system_library_that_stands_in_the_install_s_libdir_alone_links() {
    let warm = Warm::new("libdir-system");
    let archive = warm.lib.join("libkestrike_libdir_row.a");
    archive_of(&warm.tree.0, &archive, "kestrike_libdir_row", "rcs");
    warm.links("-lkestrike_libdir_row");
    let probe =
        "registry_tests::an_ena_archive_linked_without_whole_archive_fails_the_registry_query";
    let linked = warm.cargo(&["test", probe, "--lib"], "measured", None);
    let libs = linked.script.map(|script| script.libs).unwrap_or_default();
    assert!(
        libs.iter().any(|lib| lib == "dylib=kestrike_libdir_row"),
        "the plan names the library as a system library: {libs:?}\n{}",
        linked.stderr
    );
    // The status alone would pass a run whose filter names no case.
    let passing = std::format!("test {probe} ... ok");
    assert!(
        linked.passed && linked.stdout.lines().any(|line| line == passing),
        "the crate's tests and their registry probe link {}:\n{}\n{}",
        archive.display(),
        linked.stdout,
        linked.stderr
    );
    // A record of one patch set with no row, and no measure stated, gives the digest by the
    // record's place: the library's archive is staged, its line names the copy, the plan holds
    // that name, and the probe links the copy by the name it reads in the plan.
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, std::format!("Patches: {}\n", "5".repeat(64))).unwrap();
    let linked = warm.cargo(&["test", probe, "--lib"], None::<&str>, None);
    let script = linked.script.as_ref().expect("the script runs");
    let own = |lib: &&String| lib.contains("kestrike_libdir_row");
    let own: Vec<&String> = script.libs.iter().filter(own).collect();
    let [line] = own.as_slice() else {
        std::panic!("{:?}", script.libs)
    };
    let copy = line.strip_prefix("static:-bundle=").expect("a copy's line");
    let plan = std::fs::read_to_string(script.out.join("link-plan.txt")).unwrap();
    let planned = std::format!("copy {copy}");
    assert!(plan.lines().any(|line| line == planned), "{plan}");
    let copy = script.out.join(std::format!("archives/lib{copy}.a"));
    assert_eq!(std::fs::read(&copy).ok(), std::fs::read(&archive).ok());
    // With no row in the record as well, the link name ends in the SHA-256 of the copy's file.
    assert!(line.ends_with(&sha256(&copy)), "{line}");
    assert!(
        linked.passed && linked.stdout.lines().any(|line| line == passing),
        "the registry probe links the copy of {} by the plan's name:\n{}\n{}",
        archive.display(),
        linked.stdout,
        linked.stderr
    );
}

/// A library that the install's metadata names by its archive's path and bare as well gives no
/// digest, and the build passes. Over a copy of the host's install whose record states one patch
/// set and holds no row, with no measure stated: with a library of the case's own named bare, the
/// build hands on the record's digest and the library's one link line names its copy. With the
/// archive's path named beside the bare name, the build passes and hands on no digest, and the
/// library has two link lines, the plan's by the plan's copy and the bare name's by the
/// library's own name. A build script that staged the bare name's archive beside the plan's copy
/// of the same archive hands the digest on.
#[cfg(not(spdk_sys_asan))]
#[test]
fn a_library_named_by_its_archive_s_path_and_bare_gives_no_digest_and_builds() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let warm = Warm::new("path-and-bare");
    let archive = warm.lib.join("libkestrike_both_row.a");
    archive_of(&warm.tree.0, &archive, "kestrike_both_row", "rcs");
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, std::format!("Patches: {APPLIED}\n")).unwrap();
    // The digest that the script's lines hold, and its link lines of the case's library.
    let built = || {
        let built = warm.cargo(&["build"], None::<&str>, None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let script = built.script.expect("the script runs");
        let lines = std::fs::read_to_string(script.out.with_file_name("output")).unwrap();
        let handed = "cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES=";
        let digest = lines.lines().find_map(|line| line.strip_prefix(handed));
        let own = |lib: &String| lib.contains("kestrike_both_row");
        let own: Vec<String> = script.libs.into_iter().filter(own).collect();
        (digest.map(String::from), own)
    };
    warm.links("-lkestrike_both_row");
    let (digest, own) = built();
    assert_eq!(digest.as_deref(), Some(APPLIED), "the bare name alone");
    assert!(
        matches!(own.as_slice(), [line] if line.starts_with("static:-bundle=")),
        "{own:?}"
    );
    warm.links(archive.to_str().unwrap());
    let (digest, own) = built();
    assert_eq!(digest.as_deref(), Some(""), "the path and the bare name");
    let [planned, bare] = own.as_slice() else {
        std::panic!("{own:?}")
    };
    assert!(
        planned.starts_with("static:-bundle=") && planned.ends_with("kestrike_both_row"),
        "{planned}"
    );
    assert_eq!(bare, "dylib=kestrike_both_row");
}

/// Makes at `archive` an archive of one object that defines the integer `symbol`, by `ar` under
/// the option letters `letters`: `rcs` for an archive that holds its member and `rcsT` for a thin
/// one, which names the object at its place under `scratch`.
#[cfg(not(spdk_sys_asan))]
fn archive_of(scratch: &Path, archive: &Path, symbol: &str, letters: &str) {
    let source = scratch.join(std::format!("{symbol}.c"));
    let object = source.with_extension("o");
    std::fs::write(&source, std::format!("int {symbol};\n")).unwrap();
    let mut compile = Command::new("cc");
    compile.arg("-c").arg(&source).arg("-o").arg(&object);
    let mut archived = Command::new("ar");
    archived.arg(letters).arg(archive).arg(&object);
    for mut command in [compile, archived] {
        assert!(command.status().unwrap().success(), "{command:?}");
    }
}

/// The `Archive: ` lines of the archives in `lib`, as an install's build record holds them: one
/// for each regular file whose name ends in `.a`, in the byte order of the names, each the file's
/// SHA-256 by `sha256sum`, two spaces and the name.
#[cfg(not(spdk_sys_asan))]
fn archive_rows(lib: &Path) -> String {
    let entries = std::fs::read_dir(lib)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let archive = |file: &PathBuf| file.extension() == Some(OsStr::new("a")) && file.is_file();
    let mut names: Vec<OsString> = entries
        .filter(archive)
        .map(|file| file.file_name().unwrap().to_os_string())
        .collect();
    names.sort();
    let mut summed = Command::new("sha256sum");
    let summed = summed
        .arg("--")
        .args(&names)
        .current_dir(lib)
        .output()
        .unwrap();
    assert!(summed.status.success(), "sha256sum in {}", lib.display());
    let lines = String::from_utf8(summed.stdout).unwrap();
    lines
        .lines()
        .map(|line| std::format!("Archive: {line}\n"))
        .collect()
}

/// The paths that stand in the copies' directory of `script` and that no link line of a plan's
/// archive names there, and the paths that such a line names and that do not stand.
#[cfg(not(spdk_sys_asan))]
fn beside_the_plan(script: &Script) -> Vec<PathBuf> {
    let planned = script.planned().into_iter().map(|(_, copy)| copy);
    let planned: BTreeSet<PathBuf> = planned.collect();
    let stand = std::fs::read_dir(script.out.join("archives")).unwrap();
    let stand: BTreeSet<PathBuf> = stand.map(|entry| entry.unwrap().path()).collect();
    planned.symmetric_difference(&stand).cloned().collect()
}

/// The link of the Rust source `program` by the compiler that builds this crate, under the
/// link search paths `paths` in their order and the link lines `libs`, with no Cargo started.
#[cfg(not(spdk_sys_asan))]
fn linked<'p>(
    program: &Path,
    paths: impl Iterator<Item = &'p String>,
    libs: &[String],
) -> std::process::Output {
    let mut rustc = Command::new(env!("SPDK_SYS_RUSTC"));
    rustc.arg(program).arg("-o").arg(program.with_extension(""));
    for path in paths {
        rustc.arg("-L").arg(path);
    }
    let linked = rustc.args(libs.iter().flat_map(|lib| ["-l", lib.as_str()]));
    linked.output().unwrap()
}

/// The length in bytes of the longest file name that `directory` takes, found by making a file
/// there and removing it for each length tried.
#[cfg(not(spdk_sys_asan))]
fn longest_name(directory: &Path) -> usize {
    let takes = |length: usize| {
        let file = directory.join("n".repeat(length));
        let made = std::fs::File::create_new(&file).is_ok();
        if made {
            std::fs::remove_file(&file).unwrap();
        }
        made
    };
    let (mut fits, mut over) = (1, 4096);
    assert!(takes(fits) && !takes(over), "{}", directory.display());
    while over - fits > 1 {
        let middle = fits.midpoint(over);
        if takes(middle) {
            fits = middle;
        } else {
            over = middle;
        }
    }
    fits
}

/// An entry in the install's library directory under the archive name of a library that the
/// link takes by a bare name hands on the install's digest only as a regular archive of the
/// prefix's own that holds its members. Over a copy of the host's install whose metadata names
/// two more system libraries, the case's own, under a record that states one patch set and the
/// rows of the copy's archives as they stand: an archive of one object under the first library's
/// name gives the record's digest, with no measure stated and with the lane's measure of the
/// record's rows, and its copy stands in the copies' directory. Under that measure and that
/// record, a shared object that appears beside the archive runs the script at the next build,
/// which hands on no digest, and its removal runs the script again, with the digest: the library
/// directory is a rerun input under a stated measure as well. The archive gives no digest once an entry
/// stands beside it under that library's shared object's name, which the linker would take ahead
/// of the archive, nor where that entry stands with no archive. With neither entry standing, a
/// record that still holds the archive's row gives no digest, with the lane's measure of the
/// record's rows and with none: the record describes an archive that the link does not take. A
/// thin archive under the archive's name, whose member stands outside the copy, gives no digest
/// under either, though the record holds the thin file's own row and the measure is the
/// record's; the script's lines name the refused file as a rerun input, and no copy of it stays
/// in the copies' directory. A directory under that name gives no digest, and the script's lines
/// name no rerun input at it. A file of four bytes under that name, whose copy is created and
/// then fails the read of its first eight bytes, gives no digest, the build passes, and the
/// copy's file does not stay. In each state that gives no digest the copies' directory holds
/// the files that the plan's link lines name there and no other. With the archive of one object back, an archive of the second
/// library stands beside it, behind the first in the metadata, whose own name and whose shared object's fit the library directory and whose
/// copy's name does not fit the build's: that copy is not made, the build passes with no digest and with the
/// library's link line by its own name, and the first library's copy, made ahead of it, does not
/// stay. With that archive gone and a third library in the metadata whose archive name is one
/// byte longer than the library directory takes, so that its lookup fails and not as not found, the build gives no
/// digest. The second and the third name are sized from the longest file name that each
/// directory takes, which the case finds by making files there; where the directories make no
/// such second name, that one state is passed over with a printed line. A build script that held such an entry to its place under the prefix alone, read a
/// failed lookup as an absent entry, asked the shared object beside a standing archive alone,
/// named a rerun input for the archives it staged alone, failed for a copy that is not made, or
/// made the copies of a batch it gave up in the directory it publishes, fails in those states.
#[cfg(not(spdk_sys_asan))]
#[test]
fn an_entry_under_a_bare_library_s_archive_name_gives_a_digest_only_as_an_archive_of_its_members() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let warm = Warm::new("bare-entry");
    let root = &warm.tree.0;
    let syslibs = Path::new(&warm.modules).join("spdk_syslibs.pc");
    let plain = std::fs::read_to_string(&syslibs).unwrap();
    warm.links("-lkestrike_bare_row");
    let archive = warm.lib.join("libkestrike_bare_row.a");
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    // The script's lines of a build under a record of the rows `rows`, which hold `stated` as the
    // install's digest, and whether a copy of the first library's archive stands in the copies'
    // directory behind it: `measured` states the lane's measure of the rows.
    let under = |entry: &str, rows: String, measured: bool, stated: &str| {
        std::fs::write(&record, std::format!("Patches: {APPLIED}\n{rows}")).unwrap();
        let lines = root.join("archive-lines");
        std::fs::write(&lines, rows).unwrap();
        let measure = measured.then(|| sha256(&lines));
        let built = warm.cargo(&["build"], measure.as_deref(), None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let script = built.script.unwrap();
        let out = &script.out;
        let lines = std::fs::read_to_string(out.with_file_name("output")).unwrap();
        let line = std::format!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={stated}");
        let held = lines.lines().any(|held| held == line);
        assert!(held, "{entry}, measured {measured}: {lines}");
        if stated.is_empty() {
            assert_eq!(beside_the_plan(&script), [] as [PathBuf; 0], "{entry}");
        }
        let copies = std::fs::read_dir(out.join("archives")).unwrap();
        let mut copies = copies.map(|copy| copy.unwrap().file_name());
        let copied = copies.any(|copy| copy.to_str().unwrap().contains("kestrike_bare_row"));
        (lines, copied)
    };
    // The same under a record of the copy's rows as they stand.
    let handed = |entry: &str, measured: bool, stated: &str| {
        under(entry, archive_rows(&warm.lib), measured, stated)
    };
    let watched = std::format!("cargo::rerun-if-changed={}", archive.display());
    archive_of(root, &archive, "kestrike_bare_row", "rcs");
    assert!(handed("an archive", false, APPLIED).1, "no copy stands");
    handed("an archive", true, APPLIED);
    // With that measure stated and the record as it stands, a shared object that appears beside
    // the staged archive runs the script at the next build, which hands on no digest, and its
    // removal runs the script again, which hands the digest on.
    let measure = sha256(&root.join("archive-lines"));
    let again = |stated: &str| {
        let built = warm.cargo(&["build"], measure.as_str(), None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let out = built.script.unwrap().out;
        let lines = std::fs::read_to_string(out.with_file_name("output")).unwrap();
        let line = std::format!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={stated}");
        assert!(
            lines.lines().any(|held| held == line),
            "{stated:?}: {lines}"
        );
        inode(&out.join("link-plan.txt"))
    };
    let settled = again(APPLIED);
    let shared = archive.with_extension("so");
    std::fs::write(&shared, "").unwrap();
    let appeared = again("");
    assert_ne!(appeared, settled, "the shared object ran no script");
    std::fs::remove_file(&shared).unwrap();
    assert_ne!(again(APPLIED), appeared, "its removal ran no script");
    std::fs::write(&shared, "").unwrap();
    handed("a shared object beside the archive", false, "");
    let rows = archive_rows(&warm.lib);
    std::fs::remove_file(&archive).unwrap();
    handed("a shared object and no archive", false, "");
    std::fs::remove_file(&shared).unwrap();
    for measured in [true, false] {
        let gone = "a row of an archive that no longer stands";
        under(gone, rows.clone(), measured, "");
    }
    archive_of(root, &archive, "kestrike_bare_row", "rcsT");
    for measured in [false, true] {
        let (lines, copied) = handed("a thin archive", measured, "");
        assert!(lines.lines().any(|line| line == watched), "{lines}");
        assert!(!copied, "the thin file's copy stays, measured {measured}");
    }
    std::fs::remove_file(&archive).unwrap();
    std::fs::create_dir(&archive).unwrap();
    let (lines, _) = handed("a directory", false, "");
    assert!(!lines.lines().any(|line| line == watched), "{lines}");
    std::fs::remove_dir(&archive).unwrap();
    // A file of four bytes under the name: its copy is created, and the read of the copy's first
    // eight bytes then fails.
    std::fs::write(&archive, "!<ar").unwrap();
    let (_, copied) = handed("a copy that fails behind its creation", false, "");
    assert!(!copied, "the file of the copy that failed stays");
    std::fs::remove_file(&archive).unwrap();
    archive_of(root, &archive, "kestrike_bare_row", "rcs");
    // The second library's name is the longest under which the plan's copy's name fits the
    // build's directory, so the lookup of that name finds nothing and the copy's first name,
    // which is longer, is not created.
    let (installed, staged) = (longest_name(&warm.lib), longest_name(&warm.target));
    let long = "c".repeat(staged.saturating_sub("libspdk_sys_checked_.a".len()));
    if long.is_empty() || std::format!("lib{long}.so").len() > installed {
        std::println!(
            "a copy that is not made is passed over: the library directory takes a name of \
             {installed} bytes and the build's of {staged}"
        );
    } else {
        std::fs::write(&syslibs, &plain).unwrap();
        warm.links(&std::format!("-lkestrike_bare_row -l{long}"));
        let second = warm.lib.join(std::format!("lib{long}.a"));
        archive_of(root, &second, "kestrike_long_row", "rcs");
        let (lines, copied) = handed("a copy that is not made", false, "");
        let line = std::format!("cargo::rustc-link-lib=dylib={long}");
        assert!(lines.lines().any(|held| held == line), "{lines}");
        assert!(
            !copied,
            "the first library's copy stays behind the second's"
        );
        std::fs::remove_file(&second).unwrap();
    }
    let third = "k".repeat(installed + 1 - "lib.a".len());
    warm.links(&std::format!("-l{third}"));
    handed("a failed lookup", false, "");
}

/// Under a digest the link takes no archive of the install's library directory that the build
/// script's run did not read. Over a copy of the host's install whose metadata names two more
/// system libraries, the case's own: the archive of the first stands in the copy's `lib`, and
/// that of the second in a directory of the case's, which the case hands the link last, as the
/// linker's own directories stand. Under a record whose row of the first library's archive, or of
/// one of the plan's archives, states another digest than the archive's, a build hands on no
/// digest and names three link search paths, the library directory last, both where it states
/// the lane's measure of the record's rows and where it states none: the copies are held to the
/// rows that the record holds, whatever the lane states, the copies' directory behind such a
/// build holds the files that the plan's link lines name there and no other, and the program
/// below links under the script's search paths by its lines of the two libraries, each by the
/// library's own name. A record that holds two rows of
/// the first library's archive, an older digest ahead of the copy's own, gives no digest either,
/// with no measure stated. So does a record that holds the right row of every copy and two rows
/// of an archive that the link does not take, with the lane's measure of its rows and with
/// none. Under the rows of the copy's archives as
/// they stand and the lane's measure of them the build hands on the record's digest and names two
/// paths, the copies' directory and its output directory, and the first library's archive stands
/// in the copies' directory byte for byte, as a file of its own and no link to the archive, with
/// the archive and its copy among the script's rerun inputs. The archive in `lib` is then
/// exchanged for an older one of another symbol, and an archive of another symbol is made in `lib`
/// under the second library's name, with no build behind them. A
/// program that needs the two first symbols then links, by `rustc` under the script's own search
/// paths in their order and its link lines of the two libraries, the first by its copy's name
/// and the second by the library's, with no Cargo started and with
/// one path ahead of the script's, a directory of the case's that holds an archive of another
/// symbol under the first library's name and one under its checked name with no digest behind
/// it: the link takes the copy that the run read, which its
/// line names by a link name that ends in the SHA-256 of the copy's file, and finds the second
/// library in the directory handed last. A further build under
/// the same measure and the same record then runs the script, since the entries made in `lib`
/// moved that directory's time, and hands on no digest for the archives as they stand. A build script that
/// named the library directory under a digest, staged no copy of a system library's archive,
/// left the first library to the search by its own name, held no copy to its row, or named the
/// library directory to Cargo with no measure stated alone fails here.
#[cfg(not(spdk_sys_asan))]
#[test]
fn a_link_under_a_handed_digest_takes_no_archive_of_the_libdir_that_the_script_did_not_read() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const PROGRAM: &str = "#![no_main]\nextern \"C\" {\n    static kestrike_read_row: i32;\n    \
        static kestrike_system_row: i32;\n}\n#[no_mangle]\npub extern \"C\" fn main() -> i32 {\n    \
        unsafe { kestrike_read_row + kestrike_system_row }\n}\n";
    let warm = Warm::new("staged-view");
    let root = &warm.tree.0;
    warm.links("-lkestrike_read_row -lkestrike_system_row");
    let (read, system) = (warm.lib.join("libkestrike_read_row.a"), root.join("system"));
    let appeared = warm.lib.join("libkestrike_system_row.a");
    std::fs::create_dir(&system).unwrap();
    archive_of(root, &read, "kestrike_read_row", "rcs");
    archive_of(
        root,
        &system.join("libkestrike_system_row.a"),
        "kestrike_system_row",
        "rcs",
    );
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    // A build under a record of the rows `rows`, with the lane's measure of them where `measured`
    // is set and with none else: the digest that the script's lines hold, and Cargo's report of the
    // script.
    let built = |rows: &str, measured: bool| {
        std::fs::write(&record, std::format!("Patches: {APPLIED}\n{rows}")).unwrap();
        let lines = root.join("archive-lines");
        std::fs::write(&lines, rows).unwrap();
        let measure = measured.then(|| sha256(&lines));
        let built = warm.cargo(&["build"], measure.as_deref(), None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let script = built.script.expect("the script runs");
        let lines = std::fs::read_to_string(script.out.with_file_name("output")).unwrap();
        let handed = "cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES=";
        let digest = lines.lines().find_map(|line| line.strip_prefix(handed));
        (digest.map(String::from), script)
    };
    let searched = |script: &Script, libdir: bool| {
        let copies = script.out.join("archives");
        let paths = [copies.as_path(), script.out.as_path(), warm.lib.as_path()];
        let named = paths.iter().take(if libdir { 3 } else { 2 });
        let named: Vec<String> = named
            .map(|path| std::format!("native={}", path.display()))
            .collect();
        named
    };
    let rows = archive_rows(&warm.lib);
    // Whether a copy of the first library's archive stands in the copies' directory.
    let copy_of_first = |script: &Script| {
        let copies = std::fs::read_dir(script.out.join("archives")).unwrap();
        let mut copies = copies.map(|entry| entry.unwrap().path());
        let named = |copy: &PathBuf| {
            let file = copy.file_name().unwrap().to_str().unwrap();
            file.contains("kestrike_read_row")
        };
        copies.find(named)
    };
    // A row of another digest, of the first library's archive and then of one of the plan's: the
    // copies' directory holds the plan's files alone, and the program links by the plan's lines.
    let (program, ahead) = (root.join("program.rs"), root.join("ahead"));
    std::fs::write(&program, PROGRAM).unwrap();
    let last = std::format!("native={}", system.display());
    let own = |script: &Script| {
        let own = script.libs.iter().filter(|lib| lib.contains("kestrike_"));
        own.cloned().collect::<Vec<String>>()
    };
    for archive in [&read, &warm.lib.join("libspdk_nvme.a")] {
        let other = rows.replace(&sha256(archive), APPLIED);
        assert_ne!(other, rows, "{rows}");
        for measured in [true, false] {
            let (digest, script) = built(&other, measured);
            let state = std::format!("{}, measured {measured}", archive.display());
            assert_eq!(digest.as_deref(), Some(""), "{state}");
            assert_eq!(script.paths, searched(&script, true), "{state}");
            assert_eq!(beside_the_plan(&script), [] as [PathBuf; 0], "{state}");
            let own = own(&script);
            assert_eq!(
                own,
                ["dylib=kestrike_read_row", "dylib=kestrike_system_row"]
            );
            let paths = script.paths.iter().chain([&last]);
            let linked = linked(&program, paths, &own);
            assert!(linked.status.success(), "{state}: {linked:?}");
        }
    }
    // Two rows of the first library's archive, an older digest and the copy's, with no measure
    // stated: the record states that archive's digest by no one row.
    let twice = std::format!("Archive: {APPLIED}  libkestrike_read_row.a\n{rows}");
    let (digest, script) = built(&twice, false);
    assert_eq!(digest.as_deref(), Some(""), "two rows of one name");
    assert_eq!(
        script.paths,
        searched(&script, true),
        "two rows of one name"
    );
    // The right row for every copy, and two rows of an archive that the link does not take, with
    // the lane's measure of those rows and with none.
    let other = std::format!("{rows}{0}{0}", "Archive: x  libkestrike_unlinked.a\n");
    for measured in [true, false] {
        let (digest, script) = built(&other, measured);
        assert_eq!(digest.as_deref(), Some(""), "an unlinked name twice");
        assert_eq!(script.paths, searched(&script, true), "{measured}");
    }
    let (digest, script) = built(&rows, true);
    assert_eq!(digest.as_deref(), Some(APPLIED), "the copy's own rows");
    assert_eq!(script.paths, searched(&script, false));
    // The first library's copy, by its place and the end of its name alone.
    let copy = copy_of_first(&script).expect("a copy of the first library's archive");
    assert_eq!(std::fs::read(&copy).ok(), std::fs::read(&read).ok());
    assert_ne!(
        inode(&copy),
        inode(&read),
        "the copy is a link to the archive"
    );
    let lines = std::fs::read_to_string(script.out.with_file_name("output")).unwrap();
    for watched in [&read, &copy] {
        let line = std::format!("cargo::rerun-if-changed={}", watched.display());
        assert!(lines.lines().any(|held| held == line), "{line}: {lines}");
    }
    let (exchanged, plan) = (root.join("exchanged.a"), script.out.join("link-plan.txt"));
    archive_of(root, &exchanged, "kestrike_exchanged_row", "rcs");
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let opened = std::fs::File::options().write(true).open(&exchanged);
    opened.unwrap().set_modified(old).unwrap();
    std::fs::rename(&exchanged, &read).unwrap();
    archive_of(root, &appeared, "kestrike_appeared_row", "rcs");
    std::fs::create_dir(&ahead).unwrap();
    let earlier = ahead.join("libkestrike_read_row.a");
    archive_of(root, &earlier, "kestrike_earlier_row", "rcs");
    // The directory ahead also holds an archive of another symbol under the first library's
    // checked name with no digest behind it, the name that a copy of another build has there.
    let other = ahead.join("libspdk_sys_checked_kestrike_read_row.a");
    archive_of(root, &other, "kestrike_earlier_row", "rcs");
    let first = std::format!("native={}", ahead.display());
    let own = own(&script);
    // The first library's line names its copy, by the name of the copy's file between `lib` and
    // `.a`, and the second's names the library.
    let named = copy.file_stem().unwrap().to_str().unwrap();
    let named = std::format!("static:-bundle={}", named.strip_prefix("lib").unwrap());
    assert_eq!(own, [named.as_str(), "dylib=kestrike_system_row"]);
    let paths = [&first].into_iter().chain(&script.paths).chain([&last]);
    let linked = linked(&program, paths, &own);
    assert!(
        linked.status.success(),
        "the link took an archive that the script's run did not read:\n{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    // The copy's link name ends in the SHA-256 of the file that stands under it, by `sha256sum`,
    // and does not open with the prefix of the plan's copies' names, which the line of the
    // plan's `libspdk_nvme.a` shows.
    let link = named.strip_prefix("static:-bundle=").unwrap();
    assert!(link.ends_with(&sha256(&copy)), "{link}");
    let planned = |lib: &&String| lib.ends_with("spdk_nvme");
    let planned = script.libs.iter().find(planned).expect("the plan's line");
    let prefix = planned.split_once('=').unwrap().1;
    let prefix = prefix.strip_suffix("spdk_nvme").unwrap();
    assert!(!prefix.is_empty() && !link.starts_with(prefix), "{link}");
    // The two entries made in `lib` moved that directory's time: a further build under the same
    // measure and the same record runs the script, which reads the archives as they stand and
    // hands on no digest.
    let published = inode(&plan);
    let measure = sha256(&root.join("archive-lines"));
    let again = warm.cargo(&["build"], measure.as_str(), None);
    assert!(again.passed, "{}", again.stderr);
    assert_ne!(
        inode(&plan),
        published,
        "the entries made in `lib` ran no script"
    );
    let lines = again.script.unwrap().out.with_file_name("output");
    let lines = std::fs::read_to_string(lines).unwrap();
    let withheld = "cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES=";
    assert!(lines.lines().any(|line| line == withheld), "{lines}");
}

/// A directory that stands at the place of a run's own directory of the bare names' copies and
/// that the build cannot clear is neither used nor published. Over a copy of the host's install
/// whose metadata names one more system library, the case's own, whose archive stands in the
/// copy's `lib`, under a record that states one patch set and no row, with `SPDK_SYS_ARCHIVES`
/// unset: the first build hands on the record's digest and links the library by its copy's
/// name. A directory then stands at that place in the script's output directory, and in it a
/// directory that holds one file and takes no write, so the file is not removed. The next
/// build passes and hands on no digest, its line of the library names the library, its copies'
/// directory holds the files that the plan's link lines name there and no other, and a program
/// that needs the library's symbol links under the script's search paths by that line. With
/// the write bit back, a third build clears the directory and hands the digest on. Where the
/// build's user removes a file from a directory that takes no write, the second build is
/// passed over with a printed line. A build script that made its copies in a directory that
/// stood at that place, or linked from it, fails at the second build.
#[cfg(not(spdk_sys_asan))]
#[test]
fn a_directory_of_bare_copies_that_the_build_cannot_clear_is_neither_used_nor_published() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const PROGRAM: &str = "#![no_main]\nextern \"C\" {\n    static kestrike_kept_row: i32;\n}\n\
        #[no_mangle]\npub extern \"C\" fn main() -> i32 {\n    unsafe { kestrike_kept_row }\n}\n";
    let warm = Warm::new("kept-attempt");
    let root = &warm.tree.0;
    warm.links("-lkestrike_kept_row");
    let archive = warm.lib.join("libkestrike_kept_row.a");
    archive_of(root, &archive, "kestrike_kept_row", "rcs");
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    // A build behind the record written again, which runs the script: the digest that the
    // script's lines hold, its link line of the case's library, and Cargo's report of the script.
    let built = || {
        std::fs::write(&record, std::format!("Patches: {APPLIED}\n")).unwrap();
        let built = warm.cargo(&["build"], None, None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let script = built.script.expect("the script runs");
        let lines = std::fs::read_to_string(script.out.with_file_name("output")).unwrap();
        let handed = "cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES=";
        let digest = lines.lines().find_map(|line| line.strip_prefix(handed));
        let own = script.libs.iter().find(|lib| lib.contains("kestrike_"));
        let own = own.expect("the library's line").clone();
        (digest.map(String::from), own, script)
    };
    let (digest, own, script) = built();
    assert_eq!(digest.as_deref(), Some(APPLIED), "the first build");
    assert!(own.starts_with("static:-bundle="), "{own}");
    let attempt = script.out.join("archives.attempt");
    let kept = attempt.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("held"), "").unwrap();
    set_mode(&kept, 0o555);
    if std::fs::remove_file(kept.join("held")).is_err() {
        // The mode is put back ahead of a failure's report, wherever the directory then stands,
        // so a failed run leaves a tree that its owner can remove.
        let refused = std::panic::AssertUnwindSafe(|| {
            let (digest, own, script) = built();
            assert_eq!(
                digest.as_deref(),
                Some(""),
                "a directory that is not cleared"
            );
            assert_eq!(own, "dylib=kestrike_kept_row");
            assert_eq!(beside_the_plan(&script), [] as [PathBuf; 0]);
            let program = root.join("program.rs");
            std::fs::write(&program, PROGRAM).unwrap();
            let linked = linked(&program, script.paths.iter(), &[own]);
            assert!(linked.status.success(), "{linked:?}");
        });
        let refused = std::panic::catch_unwind(refused);
        for kept in [&kept, &script.out.join("archives/kept")] {
            if kept.is_dir() {
                set_mode(kept, 0o755);
            }
        }
        refused.unwrap_or_else(|failed| std::panic::resume_unwind(failed));
    } else {
        std::println!("a directory that is not cleared is passed over: its file was removed");
        set_mode(&kept, 0o755);
    }
    let (digest, own, script) = built();
    assert_eq!(digest.as_deref(), Some(APPLIED), "the directory cleared");
    assert!(own.starts_with("static:-bundle="), "{own}");
    assert!(!script.out.join("archives/kept").exists());
}

/// An archive of a library that the link takes by a bare name, which appears in the install's
/// library directory behind a build, reruns the build script at the next build of the same target
/// directory under the same environment, and that run hands on no digest. Over a copy of the
/// host's install whose metadata names one more system library, the case's own, so that the
/// copy's `lib` holds no archive of that name whatever the host's install holds, and whose record
/// states one patch set, with `SPDK_SYS_ARCHIVES` unset in every build, the first build hands on
/// the record's digest, and a second build with nothing changed runs no script: a run publishes
/// the link plan by a rename, so the plan's inode stands. A link then stands in `lib` under that
/// archive's name and leads to a file outside the copy whose time is older than every run. The
/// third build runs the script again, whose lines hold no digest, and a fourth with nothing
/// changed runs none. With the link removed, the fifth runs the script once more and hands on the
/// record's digest. A link that leads nowhere under that name then gives no digest at the sixth
/// build, and the digest again at the seventh, with the link removed. The prefix then takes a
/// mode under which the build's user may search it and not list it, a build settles under it,
/// and the link that leads out stands in `lib` again: the next build runs the script, whose
/// lines hold no digest and name the library directory as a rerun input of its own. A build script that named no
/// rerun input for such an archive, or one that
/// Cargo holds unchanged for a file of an older time, keeps the first build's digest over a link
/// that takes the outside file; one that named the archive's missing path, which Cargo reruns at
/// every build, fails at the second build; one that named nothing for an archive that stands
/// fails at the fifth; one that named the prefix alone, which Cargo reads by its own time where
/// it may not list it, runs no script at the last build.
#[cfg(not(spdk_sys_asan))]
#[test]
fn an_archive_of_a_bare_name_that_appears_in_the_libdir_reruns_the_script_with_no_digest() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let warm = Warm::new("bare-candidate");
    warm.links("-lkestrike_appears_row");
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, std::format!("Patches: {APPLIED}\n")).unwrap();
    // The script's lines, and the inode of the link plan that its last run published.
    let built = || {
        let built = warm.cargo(&["build"], None::<&str>, None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let out = built.script.unwrap().out;
        let lines = std::fs::read_to_string(out.with_file_name("output")).unwrap();
        (lines, inode(&out.join("link-plan.txt")))
    };
    let handed = |lines: &str, stated: &str| {
        let line = std::format!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={stated}");
        lines.lines().any(|held| held == line)
    };
    let (first, published) = built();
    assert!(handed(&first, APPLIED), "{first}");
    assert_eq!(
        built().1,
        published,
        "a build with nothing changed ran the script"
    );
    let bare = warm.lib.join("libkestrike_appears_row.a");
    let outside = warm.tree.0.join("outside.a");
    std::fs::write(&outside, "!<arch>\n").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let opened = std::fs::File::options().write(true).open(&outside).unwrap();
    opened.set_modified(old).unwrap();
    std::os::unix::fs::symlink(&outside, &bare).unwrap();
    let (third, appeared) = built();
    assert_ne!(
        appeared, published,
        "the archive that appeared ran no script"
    );
    assert!(handed(&third, ""), "{third}");
    assert_eq!(
        built().1,
        appeared,
        "a build behind that run ran the script"
    );
    std::fs::remove_file(&bare).unwrap();
    let (fifth, removed) = built();
    assert_ne!(
        removed, appeared,
        "the archive that was removed ran no script"
    );
    assert!(handed(&fifth, APPLIED), "{fifth}");
    // A link that leads nowhere stands under that name, and is removed again: each exchange moves
    // the directory's time, the check holds the entry as a planned archive, and the digest returns.
    std::os::unix::fs::symlink(warm.tree.0.join("absent"), &bare).unwrap();
    let (sixth, nowhere) = built();
    assert_ne!(
        nowhere, removed,
        "the link that leads nowhere ran no script"
    );
    assert!(handed(&sixth, ""), "{sixth}");
    std::fs::remove_file(&bare).unwrap();
    let (seventh, absent) = built();
    assert_ne!(absent, nowhere, "the link that was removed ran no script");
    assert!(handed(&seventh, APPLIED), "{seventh}");
    // The build's user may then search the prefix and not list it: Cargo reads such a prefix by
    // its own time, which an entry made in `lib` does not move, and the library directory by its
    // own line. A user who may list any directory reruns by the prefix's line as well, so the
    // library directory's line is held beside the rerun. The mode is put back ahead of a
    // failure's report, so a failed run leaves a prefix that its owner can remove.
    let prefix = warm.lib.parent().unwrap();
    let listed = mode_of(prefix);
    set_mode(prefix, 0o111);
    let searched = std::panic::AssertUnwindSafe(|| {
        let settled = built().1;
        std::os::unix::fs::symlink(&outside, &bare).unwrap();
        let (ninth, appeared) = built();
        assert_ne!(appeared, settled, "under a prefix that is not listed");
        assert!(handed(&ninth, ""), "{ninth}");
        ninth
    });
    let searched = std::panic::catch_unwind(searched);
    set_mode(prefix, listed);
    let lines = searched.unwrap_or_else(|failed| std::panic::resume_unwind(failed));
    let named = std::format!("cargo::rerun-if-changed={}", warm.lib.display());
    assert!(lines.lines().any(|line| line == named), "{lines}");
}

/// With no measure stated, `share` switched to a tree outside the prefix and back reruns the build
/// script each time, though no record is touched, and so does a record created under a prefix
/// that held no `share`. Over a copy of the host's install with `SPDK_SYS_ARCHIVES` unset in every
/// build of one target directory: the first build, over a copy with no `share`, hands on no
/// digest, and a second build with nothing changed runs no script: a run publishes the link plan
/// by a rename, so the plan's inode stands. The copy's `share` is then made with a record that
/// states one patch set, beside a
/// second tree whose record states another, and the second build hands on the copy's digest. The
/// copy's `share` then moves to another name beside it and a link
/// to the second tree takes its place: every file there is older than the last run, the build
/// passes, the script runs and hands on no digest, since that record stands outside the prefix.
/// With `share` back, the script runs again and hands on the copy's digest. A build script that
/// named the record's directory and the record alone runs at neither exchange, and keeps the first
/// digest over the second tree's record; one that named nothing for a prefix with no `share`
/// runs no script once the record is made, and keeps no digest.
#[cfg(not(spdk_sys_asan))]
#[test]
fn a_share_switched_to_a_tree_outside_the_prefix_and_back_reruns_the_script_each_time() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const FOREIGN: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let warm = Warm::new("switched-share");
    let (share, foreign) = (
        warm.lib.with_file_name("share"),
        warm.tree.0.join("foreign"),
    );
    // Whether the script's lines hold `stated` as the install's digest, and the inode of the link
    // plan that its last run published.
    let built = |stated: &str| {
        let built = warm.cargo(&["build"], None::<&str>, None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let out = built.script.unwrap().out;
        let lines = std::fs::read_to_string(out.with_file_name("output")).unwrap();
        let line = std::format!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={stated}");
        assert!(
            lines.lines().any(|held| held == line),
            "{stated:?}: {lines}"
        );
        inode(&out.join("link-plan.txt"))
    };
    let none = built("");
    assert_eq!(built(""), none, "an unchanged build ran the script");
    for (tree, patches) in [(&share, APPLIED), (&foreign, FOREIGN)] {
        std::fs::create_dir_all(tree.join("spdk-sys")).unwrap();
        let record = tree.join("spdk-sys/build.txt");
        std::fs::write(record, std::format!("Patches: {patches}\n")).unwrap();
    }
    let first = built(APPLIED);
    let kept = share.with_file_name("share-kept");
    std::fs::rename(&share, &kept).unwrap();
    std::os::unix::fs::symlink(&foreign, &share).unwrap();
    let switched = built("");
    assert_ne!(switched, first, "the switched `share` ran no script");
    std::fs::remove_file(&share).unwrap();
    std::fs::rename(&kept, &share).unwrap();
    assert_ne!(built(APPLIED), switched, "`share` back ran no script");
}

/// With no measure stated, a linked archive of the prefix's own `lib` that is exchanged between
/// two builds for a link to a file outside the prefix gives no digest at the next build, though
/// that file is older than every run. Over a copy of the host's install whose record states one
/// patch set, with `SPDK_SYS_ARCHIVES` unset in both builds of one target directory: the first
/// build hands on the record's digest. One linked archive then moves out of the copy, which keeps
/// its time, and a link to it takes its name. The second build passes, runs the script and hands
/// on no digest. A build script that named each archive by its path alone, whose time Cargo reads
/// through the link as the older file's, runs no script and keeps the digest.
#[cfg(not(spdk_sys_asan))]
#[test]
fn an_archive_exchanged_for_a_link_to_an_older_file_outside_the_prefix_gives_no_digest() {
    const APPLIED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let warm = Warm::new("exchanged-archive");
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, std::format!("Patches: {APPLIED}\n")).unwrap();
    let built = |stated: &str| {
        let built = warm.cargo(&["build"], None::<&str>, None);
        assert!(built.passed, "the install's copy builds:\n{}", built.stderr);
        let out = built.script.unwrap().out;
        let lines = std::fs::read_to_string(out.with_file_name("output")).unwrap();
        let line = std::format!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={stated}");
        assert!(
            lines.lines().any(|held| held == line),
            "{stated:?}: {lines}"
        );
        inode(&out.join("link-plan.txt"))
    };
    let first = built(APPLIED);
    let (archive, outside) = (
        warm.lib.join("libspdk_nvme.a"),
        warm.tree.0.join("libspdk_nvme.a"),
    );
    std::fs::rename(&archive, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &archive).unwrap();
    assert_ne!(built(""), first, "the exchanged archive ran no script");
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_refuses_a_metadata_path_with_an_entry_that_is_no_absolute_path() {
    let mut warm = Warm::new("relative-metadata");
    let absolute = PathBuf::from(&warm.modules);
    let krate = std::fs::canonicalize(env!("CARGO_MANIFEST_DIR")).unwrap();
    let shared = krate
        .components()
        .zip(absolute.components())
        .take_while(|(here, there)| here == there)
        .count();
    let relative: PathBuf = krate
        .components()
        .skip(shared)
        .map(|_| std::path::Component::ParentDir)
        .chain(absolute.components().skip(shared))
        .collect();
    assert!(relative.is_relative(), "{}", relative.display());
    assert_eq!(
        std::fs::canonicalize(krate.join(&relative)).unwrap(),
        absolute,
        "{} names the metadata from the crate's directory",
        relative.display()
    );
    let (absolute, relative) = (absolute.to_str().unwrap(), relative.to_str().unwrap());
    for (value, entry) in [
        (relative.to_string(), relative),
        (std::format!("{absolute}:{relative}"), relative),
        (std::format!("{absolute}:"), ""),
    ] {
        warm.modules = value.clone().into();
        let refused = warm.cargo(&["build"], "measured", None);
        assert!(!refused.passed, "{value}: {}", refused.stderr);
        let reason = std::format!(
            "SPDK_PKG_CONFIG_PATH is `{value}`, whose entry `{entry}` is no absolute path"
        );
        assert!(
            refused.stderr.contains(&reason),
            "{value}: {}",
            refused.stderr
        );
    }
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_names_the_variable_and_the_install_script_where_its_directory_holds_no_metadata() {
    let mut warm = Warm::new("no-metadata");
    let empty = warm.tree.0.join("empty");
    private(&empty);
    warm.modules = empty.clone().into_os_string();
    let refused = warm.cargo(&["build"], None, None);
    assert!(
        !refused.passed,
        "an empty directory builds:\n{}",
        refused.stderr
    );
    for named in [
        std::format!(
            "no usable pkg-config metadata in {}, the value of SPDK_PKG_CONFIG_PATH or its default",
            empty.display()
        ),
        "crates/spdk-sys/native/install.sh build PREFIX makes the install, and \
         SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig names it"
            .to_string(),
        "(see crates/spdk-sys/src/lib.rs)".to_string(),
    ] {
        assert!(
            refused.stderr.contains(&named),
            "{named}: {}",
            refused.stderr
        );
    }
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_refused_rerun_leaves_the_copies_and_the_plan_of_the_last_run_that_passed() {
    let warm = Warm::new("refused-rerun");
    let script = warm.built();
    let stood = standing(&script);
    warm.one_patch();
    let refused = warm.cargo(&["build"], "measured-again", None);
    assert!(!refused.passed, "{}", refused.stderr);
    assert!(refused.stderr.contains(ONE_PATCH), "{}", refused.stderr);
    assert!(
        resampled(&stood) == stood,
        "the refused run wrote a checked copy or the link plan"
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_refusal_snapshot_reads_a_copy_written_again_in_place_with_its_own_bytes_and_time() {
    use std::io::Write;
    let warm = Warm::new("snapshot");
    let script = warm.built();
    let stood = standing(&script);
    assert_eq!(stood.len(), script.planned().len() + 2);
    assert_eq!(resampled(&stood), stood);
    let checked = script.copy("libspdk_env_dpdk.a");
    let (rewritten, bytes, ..) = stood[2..]
        .iter()
        .find(|(file, ..)| *file != checked)
        .expect("the plan publishes a second archive");
    let kept = std::fs::metadata(rewritten).unwrap().modified().unwrap();
    let mut opened = std::fs::File::options()
        .write(true)
        .open(rewritten)
        .unwrap();
    opened.write_all(bytes).unwrap();
    opened.set_modified(kept).unwrap();
    drop(opened);
    let after = resampled(&stood);
    let moved: Vec<&Path> = after
        .iter()
        .zip(&stood)
        .filter(|(now, then)| now != then)
        .map(|(now, _)| now.0.as_path())
        .collect();
    assert_eq!(moved, [rewritten.as_path()]);
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_refuses_a_thin_archive_of_the_install_by_its_path() {
    let warm = Warm::new("thin-archive");
    let archive = warm.lib.join("librte_eal.a");
    std::fs::write(&archive, "!<thin>\n").unwrap();
    let refused = warm.cargo(&["build"], "measured", None);
    assert!(!refused.passed, "the build links a thin archive");
    let named = std::format!(
        "{} opens with \"!<thin>\\n\", not the `!<arch>` magic",
        archive.display()
    );
    assert!(refused.stderr.contains(&named), "{}", refused.stderr);
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn each_archive_check_reads_the_staged_copy_of_its_archive() {
    let mut warm = Warm::new("checked-copy");
    let stub = warm.tree.0.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let log = warm.tree.0.join("operands");
    for program in ["nm", "objdump"] {
        let body = std::format!(
            "printf '{program} %s %s\\n' \"${{LC_ALL-unset}}\" \"${{@: -1}}\" >> '{}'\nPATH=${{PATH#*:}} exec {program} \"$@\"\n",
            log.display()
        );
        executable(&stub, program, &body);
    }
    let behind = std::env::split_paths(&warm.path);
    warm.path = std::env::join_paths(std::iter::once(stub).chain(behind)).unwrap();
    warm.locale = Some("POSIX");
    let staged = warm.built().out.join("archives.staged");
    let operands = std::fs::read_to_string(&log).unwrap();
    let mut read: Vec<&str> = operands.lines().collect();
    read.sort_unstable();
    let checked = [
        ("nm", "rte_bus_pci"),
        ("nm", "rte_eal"),
        ("nm", "rte_net_ena"),
        ("nm", "spdk_env_dpdk"),
        ("nm", "spdk_nvme"),
        ("objdump", "rte_net_ena"),
    ]
    .map(|(program, archive)| {
        let copy = staged.join(std::format!("libspdk_sys_checked_{archive}.a"));
        std::format!("{program} C {}", copy.display())
    });
    assert_eq!(read, checked.each_ref().map(String::as_str), "{operands}");
}

/// The single object in `archive` exposes both ENA queue release functions through `ena_ops`.
/// With `guarded`, each function returns for a null queue slot before reading through it.
/// With `reported`, `ena_copy_customer_metrics` returns `-EINVAL` for a count other than 6, and
/// `ena_xstats_get_by_id` returns 0 before reading `metrics` if the copy returns a nonzero value.
/// The C text `marks` stands behind the functions in the object's source, for a case that has
/// the driver define a mark of the patch set.
#[cfg(not(spdk_sys_asan))]
fn ena_archive(scratch: &Path, archive: &Path, guarded: bool, reported: bool, marks: &str) {
    const SOURCE: &str = "\
struct ring { void *info; void *refill; int configured; };
struct data { void **rx_queues; void **tx_queues; };
struct dev { struct data *data; unsigned long metrics_num; };
void rte_free(void *);
int ena_com_get_customer_metrics(struct dev *dev, char *buffer, unsigned len);
#ifdef GUARDED
#define GUARD if (!ring) return;
#else
#define GUARD
#endif
#ifdef REPORTED
#define RESULT int
#define FAILED(rc) return (rc)
#define READ(copy) if ((copy) != 0) return 0
#else
#define RESULT void
#define FAILED(rc) return
#define READ(copy) copy
#endif
static void ena_rx_queue_release(struct dev *dev, unsigned short qid)
{
	struct ring *ring = dev->data->rx_queues[qid];
	GUARD
	rte_free(ring->info);
	ring->info = 0;
	rte_free(ring->refill);
	ring->refill = 0;
	ring->configured = 0;
}
static void ena_tx_queue_release(struct dev *dev, unsigned short qid)
{
	struct ring *ring = dev->data->tx_queues[qid];
	GUARD
	rte_free(ring->info);
	ring->info = 0;
	ring->configured = 0;
}
static __attribute__((noinline)) RESULT ena_copy_customer_metrics(struct dev *dev, unsigned long *buf,
								 unsigned long num_metrics)
{
	int rc;
	if (num_metrics != 6)
		FAILED(-22);
	rc = ena_com_get_customer_metrics(dev, (char *)buf, 48);
	FAILED(rc);
}
static int ena_xstats_get_by_id(struct dev *dev, const unsigned long *ids, unsigned long *values, unsigned n)
{
	unsigned long metrics[6];
	int valid = 0;
	READ(ena_copy_customer_metrics(dev, metrics, dev->metrics_num));
	for (unsigned i = 0; i < n; ++i)
		if (ids[i] < 6)
			values[valid++] = metrics[ids[i]];
	return valid;
}
void (*const ena_ops[2])(struct dev *, unsigned short) = { ena_rx_queue_release, ena_tx_queue_release };
int (*const ena_xstats_by_id)(struct dev *, const unsigned long *, unsigned long *, unsigned) = ena_xstats_get_by_id;
";
    let (source, object) = (scratch.join("ena.c"), scratch.join("ena.o"));
    let made = scratch.join("ena.a");
    std::fs::write(&source, std::format!("{SOURCE}{marks}")).unwrap();
    match std::fs::remove_file(&made) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            std::panic!("{}: {error}", made.display())
        }
        _ => {}
    }
    let define = if guarded { "-DGUARDED" } else { "-UGUARDED" };
    let result = if reported { "-DREPORTED" } else { "-UREPORTED" };
    let compiled = Command::new("cc")
        .args(["-c", "-O2", define, result])
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .status()
        .unwrap();
    assert!(compiled.success(), "cc");
    let archived = Command::new("ar")
        .arg("rcs")
        .arg(&made)
        .arg(&object)
        .status()
        .unwrap();
    assert!(archived.success(), "ar");
    std::fs::write(archive, std::fs::read(&made).unwrap()).unwrap();
}

/// The build requires the null test of `native/patches/0002-ena-skip-null-queue-release.patch`
/// in both queue release functions of the staged `librte_net_ena.a`.
#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_refuses_an_install_whose_ena_driver_releases_a_queue_without_its_null_test() {
    let warm = Warm::new("ena-guard");
    let archive = warm.lib.join("librte_net_ena.a");
    ena_archive(&warm.tree.0, &archive, false, true, "");
    let refused = warm.cargo(&["build"], "measured", None);
    assert!(
        !refused.passed,
        "the build takes an ENA driver that releases a null queue slot:\n{}",
        refused.stderr
    );
    let named = std::format!(
        "{}'s ena_rx_queue_release holds no branch on a 64-bit zero test, the null test of a \
         queue slot that 0002-ena-skip-null-queue-release.patch adds, so the close of a port \
         that holds a null slot reads through a null pointer; \
         build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than the prefix of the refused install, \
         absent or an empty directory, since the script overwrites no prefix that is not empty, \
         and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
         install's own build that names no destination, --enable-asan and --target-arch where it \
         took them, since a build without them gives an install of another kind; the destination \
         goes as the positional PREFIX alone",
        archive.display()
    );
    assert!(refused.stderr.contains(&named), "{}", refused.stderr);
    ena_archive(&warm.tree.0, &archive, true, true, "");
    let built = warm.cargo(&["build"], "measured", None);
    assert!(
        built.passed,
        "the build refuses an ENA driver that holds the null test:\n{}",
        built.stderr
    );
}

/// The build requires the `-EINVAL` of `native/patches/0004-ena-report-failed-metrics-copy.patch`
/// in `ena_copy_customer_metrics` of the staged `librte_net_ena.a`.
#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_refuses_an_install_whose_ena_driver_returns_no_einval_from_its_metrics_copy() {
    let warm = Warm::new("ena-metrics");
    let archive = warm.lib.join("librte_net_ena.a");
    ena_archive(&warm.tree.0, &archive, true, false, "");
    let refused = warm.cargo(&["build"], "measured", None);
    assert!(
        !refused.passed,
        "the build takes an ENA driver whose metrics copy returns nothing:\n{}",
        refused.stderr
    );
    let prefix = warm.lib.parent().unwrap().display();
    let named = std::format!(
        "{}'s ena_copy_customer_metrics moves no -22 into a 32-bit register, the -EINVAL that \
         0004-ena-report-failed-metrics-copy.patch returns for a count of metrics that is not \
         the capability's, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/0004-ena-report-failed-metrics-copy.patch and a read of \
         a metric by its ID behind a failed copy counts bytes of the stack as the metric; \
         build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than {prefix}, absent or an empty \
         directory, since the script overwrites no prefix that is not empty, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused install's \
         own build that names no destination, --enable-asan and --target-arch where it took them, \
         since a build without them gives an install of another kind; the destination goes as the \
         positional PREFIX alone",
        archive.display()
    );
    assert!(refused.stderr.contains(&named), "{}", refused.stderr);
    ena_archive(&warm.tree.0, &archive, true, true, "");
    let built = warm.cargo(&["build"], "measured", None);
    assert!(
        built.passed,
        "the build refuses an ENA driver whose metrics copy returns -EINVAL:\n{}",
        built.stderr
    );
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_holds_each_copy_it_links_to_the_lane_s_row_of_its_archive() {
    let mut warm = Warm::new("lane-rows");
    let rows = archive_rows(&warm.lib);
    let file = warm.tree.0.join("rows");
    let summed = |rows: &str| {
        std::fs::write(&file, rows).unwrap();
        sha256(&file)
    };
    let measure = summed(&rows);
    warm.rows = Some(rows.clone());
    let built = warm.cargo(&["build"], measure.as_str(), None);
    assert!(built.passed, "each copy matches its row:\n{}", built.stderr);
    let script = built.script.expect("Cargo reports the build script's run");
    let plan = std::fs::read_to_string(script.out.join("link-plan.txt")).unwrap();
    let first = |kind: &str| {
        let line = plan.lines().find_map(|line| line.strip_prefix(kind));
        PathBuf::from(line.unwrap_or_else(|| std::panic!("no line of {kind}in {plan}")))
    };
    let (whole, bundled) = (first("archive "), first("static "));
    // The build checks each linked archive copy against its lane row whether build.txt is empty,
    // contains only Patches, or also contains the archive rows.
    let record = warm.lib.with_file_name("share").join("spdk-sys/build.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    let patches = std::format!("Patches: {}\n", "5".repeat(64));
    for recorded in [String::new(), std::format!("{patches}{rows}"), patches] {
        std::fs::write(&record, &recorded).unwrap();
        for archive in [&whole, &bundled] {
            let (stood, measured) = (std::fs::read(archive).unwrap(), sha256(archive));
            archive_of(&warm.tree.0, archive, "changed_behind_the_measure", "rs");
            let refused = warm.cargo(&["build"], measure.as_str(), None);
            let named = std::format!(
                "the copy of {} has the SHA-256 {}, and the lane measured {measured} for that \
                 archive, so the archive changed behind the lane's measure",
                archive.display(),
                sha256(archive)
            );
            std::fs::write(archive, stood).unwrap();
            assert!(
                !refused.passed && refused.stderr.contains(&named),
                "{recorded:?}: {}",
                refused.stderr
            );
        }
        let again = warm.cargo(&["build"], measure.as_str(), None);
        assert!(again.passed, "{recorded:?}: {}", again.stderr);
    }
    let row = std::format!("  {}", whole.file_name().unwrap().to_str().unwrap());
    let kept = rows.lines().filter(|line| !line.ends_with(&row));
    let fewer: String = kept.map(|line| std::format!("{line}\n")).collect();
    let repeated = rows.lines().find(|line| line.ends_with(&row)).unwrap();
    let twice = std::format!("{rows}{repeated}\n");
    for (stated, reason) in [
        (fewer, "the lane's measure holds no row for"),
        (twice, "the lane's measure holds two rows for"),
    ] {
        let measure = summed(&stated);
        warm.rows = Some(stated);
        let refused = warm.cargo(&["build"], measure.as_str(), None);
        let named = std::format!("{reason} {}", whole.display());
        assert!(
            !refused.passed && refused.stderr.contains(&named),
            "{named}: {}",
            refused.stderr
        );
    }
    warm.rows = None;
    let alone = warm.cargo(&["build"], measure.as_str(), None);
    assert!(alone.passed, "the digest alone builds:\n{}", alone.stderr);
    warm.rows = Some(std::format!("{rows}\n"));
    let changed = warm.cargo(&["build"], measure.as_str(), None);
    assert!(
        !changed.passed
            && changed
                .stderr
                .contains("SPDK_SYS_ARCHIVE_ROWS holds rows with the SHA-256"),
        "a change of the rows alone reruns the script: {}",
        changed.stderr
    );
    warm.rows = Some(rows);
    for (stated, named) in [(Some("measured"), "measured"), (None, "none")] {
        let refused = warm.cargo(&["build"], stated, None);
        let reason = std::format!(
            "SPDK_SYS_ARCHIVE_ROWS holds rows with the SHA-256 {measure}, and SPDK_SYS_ARCHIVES \
             states {named}; a lane exports both from one measure"
        );
        assert!(
            !refused.passed && refused.stderr.contains(&reason),
            "{reason}: {}",
            refused.stderr
        );
    }
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn the_build_refuses_a_bus_size_from_an_nm_that_failed_and_a_size_that_is_no_number() {
    let mut warm = Warm::new("bus-size");
    let bus = warm.lib.join("librte_bus_pci.a");
    let inherited = warm.path.clone();
    for (case, listing, reason) in [
        (
            "failed",
            r#"nm "$@"; echo "nm: the stand-in fails" >&2; exit 1"#,
            std::format!(
                "reading symbols of {}: exit status: 1: nm: the stand-in fails",
                bus.display()
            ),
        ),
        (
            "no-number",
            r#"nm "$@" | sed 's/^\([0-9a-f]* \)[0-9a-f]*\( D rte_pci_bus\)$/\100000000000000zz\2/'"#,
            std::format!(
                "{} gives rte_pci_bus the size `00000000000000zz`, which is no hexadecimal number",
                bus.display()
            ),
        ),
    ] {
        let stub = warm.tree.0.join(case);
        std::fs::create_dir(&stub).unwrap();
        let body = std::format!(
            "PATH=${{PATH#*:}}\ncase \" $* \" in\n  *\" -S \"*) {listing} ;;\n  *) exec nm \"$@\" ;;\nesac\n"
        );
        executable(&stub, "nm", &body);
        let behind = std::env::split_paths(&inherited);
        warm.path = std::env::join_paths(std::iter::once(stub).chain(behind)).unwrap();
        let refused = warm.cargo(&["build"], "measured", None);
        assert!(!refused.passed, "{case}: the build took the bus size");
        assert!(
            refused.stderr.contains(&reason),
            "{case}: {}",
            refused.stderr
        );
    }
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn the_build_refuses_an_install_whose_share_is_a_link_before_it_writes_its_inputs() {
    let tree = Tree::new("install-linked-share");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let linking =
        std::format!("{HONORING_MAKE}ln -s \"$TMPDIR/words/elsewhere\" \"${{into%/lib}}/share\"\n");
    build_stubs(&stub, HONORING_CONFIGURE, &linking);
    let dir = root.join("case");
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let built = built_at(root, &dir, &dir.join("prefix"), None);
    if unlisted(root, &built.stderr) {
        return;
    }
    assert!(!built.success, "the build exited 0");
    let line = std::format!(
        "install.sh: {}/share/spdk-sys stands behind a link of the install",
        dir.join("prefix").display()
    );
    assert!(built.stderr.contains(&line), "{}", built.stderr);
    let held = entries(&elsewhere);
    assert!(held.is_empty(), "the build wrote {held:?} through the link");
}

/// `build` requests the second `identity` answer between its emptiness check and its copy.
const PLANTING_LAUNCHER: &str = "case $2 in\n  \
    prefix) printf '%s\\ndirectory %s\\n' \"$3\" \"$(stat -c '%d %i' -- \"$3\")\" ;;\n  \
    identity) count=$(($(cat \"$REPLIES/calls\" 2>/dev/null || echo 0) + 1))\n    \
    echo \"$count\" > \"$REPLIES/calls\"\n    \
    [ \"$count\" != \"$(cat \"$REPLIES/at\")\" ] || . \"$REPLIES/plant\"\n    \
    stat -L -c '%d %i' -- \"$3\" ;;\n  \
    cleared) shift 3; exec env -i PATH=\"$PATH\" HOME=\"$HOME\" TMPDIR=\"$TMPDIR\" \"$@\" ;;\n\
    esac\n";

#[test]
fn the_build_s_copy_replaces_an_entry_made_behind_its_emptiness_check() {
    let tree = Tree::new("install-planted");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let copy = under_a_stand_in_launcher(root);
    executable(&root.join("checkout/scripts"), "tool.sh", PLANTING_LAUNCHER);
    let replies = root.join("replies");
    std::fs::create_dir(&replies).unwrap();
    let victim = replies.join("victim");
    std::fs::write(&victim, "kept\n").unwrap();
    let plant = "mkdir lib && ln -s \"$REPLIES/victim\" lib/libspdk_stub.a\n";
    std::fs::write(replies.join("plant"), plant).unwrap();
    std::fs::write(replies.join("at"), "2\n").unwrap();
    let dir = root.join("case");
    let prefix = dir.join("prefix");
    std::fs::create_dir_all(&prefix).unwrap();
    if !in_list(root) {
        return;
    }
    let start = Start {
        script: copy,
        variables: &[("REPLIES", replies.as_os_str())],
        directory: None,
    };
    let built = built_as(root, &dir, &prefix, None, &start);
    assert_eq!(
        std::fs::read_to_string(replies.join("calls"))
            .ok()
            .as_deref(),
        Some("3\n"),
        "the build compares its directory ahead of the copy and behind it: {}",
        built.stderr
    );
    assert_eq!(
        std::fs::read_to_string(&victim).unwrap(),
        "kept\n",
        "the copy wrote through the planted link: {}",
        built.stderr
    );
    let archive = std::fs::symlink_metadata(prefix.join("lib/libspdk_stub.a")).unwrap();
    assert!(archive.is_file(), "the copy left the planted link in place");
    let second = root.join("second");
    let (prefix, aside) = (second.join("prefix"), second.join("aside"));
    std::fs::create_dir_all(&prefix).unwrap();
    let swap = "mv \"$3\" \"${3%/*}/aside\" && mkdir \"$3\"\n";
    std::fs::write(replies.join("plant"), swap).unwrap();
    std::fs::write(replies.join("at"), "3\n").unwrap();
    std::fs::remove_file(replies.join("calls")).unwrap();
    let built = built_as(root, &second, &prefix, None, &start);
    let line = std::format!(
        "install.sh: {0} no longer names {0}, the directory the build judged before its clone",
        prefix.display()
    );
    assert!(!built.success, "the build exited 0");
    assert!(built.stderr.contains(&line), "{}", built.stderr);
    assert!(
        aside.join("lib/libspdk_stub.a").is_file() && !aside.join("share").exists(),
        "the judged directory holds the copy and no file of the build's own: {}",
        built.stderr
    );
    assert!(
        entries(&prefix).is_empty(),
        "the build wrote under the new directory"
    );
}

#[test]
fn the_header_digest_starts_its_compiler_without_its_caller_s_cpath() {
    let tree = Tree::new("header-digest-cpath");
    let root = &tree.0;
    let (krate, decoy, include) = (root.join("crate"), root.join("decoy"), root.join("include"));
    for dir in [&krate.join("native"), &decoy, &include] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let bindings = "#include <own.h>\n#include <stdint.h>\n";
    std::fs::write(krate.join("native/bindings.h"), bindings).unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    let poisoned = "#error \"CPATH reached the compiler\"\n";
    std::fs::write(decoy.join("stdint.h"), poisoned).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/header-digest.sh");
    std::fs::copy(script, krate.join("native/header-digest.sh")).unwrap();
    let flag = std::format!("-I{}", include.display());
    let digest = |cpath: Option<&Path>| {
        let mut command = Command::new("bash");
        command
            .arg("native/header-digest.sh")
            .arg(&include)
            .arg(&flag)
            .current_dir(&krate)
            .env_remove("CDPATH")
            .env_remove("BASH_ENV")
            .env_remove("CPATH");
        if let Some(cpath) = cpath {
            command.env("CPATH", cpath);
        }
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{cpath:?}: {stderr}");
        String::from_utf8(output.stdout).unwrap()
    };
    let plain = digest(None);
    assert!(one_digest(&plain, 64), "{plain:?}");
    assert_eq!(digest(Some(&decoy)), plain);
}

#[test]
fn the_build_installs_into_an_absent_prefix_whose_last_name_is_one_dash() {
    let tree = Tree::new("install-dash");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let dir = root.join("case");
    std::fs::create_dir(&dir).unwrap();
    let built = built_at(root, &dir, &dir.join("-"), None);
    if unlisted(root, &built.stderr) {
        return;
    }
    assert!(
        dir.join("-/lib/libspdk_stub.a").is_file(),
        "the prefix holds no archive: {}",
        built.stderr
    );
    assert!(built.inputs.is_some(), "{}", built.stderr);
}

#[test]
fn the_build_keeps_the_mode_of_a_prefix_that_stands() {
    let tree = Tree::new("install-mode");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let dir = root.join("case");
    let prefix = dir.join("prefix");
    std::fs::create_dir_all(&prefix).unwrap();
    set_mode(&prefix, 0o750);
    let built = built_at(root, &dir, &prefix, None);
    if unlisted(root, &built.stderr) {
        return;
    }
    assert!(
        prefix.join("lib/libspdk_stub.a").is_file(),
        "the prefix holds no archive: {}",
        built.stderr
    );
    assert_eq!(mode_of(&prefix), 0o750, "{}", built.stderr);
}

/// The tool refuses a PREFIX that stands with a group or other write bit ahead of the clone, and
/// `build` reads the mode of the directory it entered once more ahead of its copy. A judged
/// directory of mode 0755 that gained such a bit during the build ends the build with no entry
/// made in it.
#[test]
fn the_build_installs_nothing_into_a_judged_directory_whose_mode_gained_a_write_bit() {
    let tree = Tree::new("install-opened");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    for (case, opened) in [("a-group-bit", 0o775), ("an-other-bit", 0o757)] {
        let dir = root.join(case);
        let judged = dir.join("judged");
        std::fs::create_dir_all(&judged).unwrap();
        set_mode(&judged, 0o755);
        let during = std::format!("chmod {opened:o} \"$TMPDIR/words/judged\"\n");
        std::fs::write(dir.join("during"), during).unwrap();
        let built = built_at(root, &dir, &judged, None);
        if unlisted(root, &built.stderr) {
            return;
        }
        assert!(
            built.cloned,
            "{case}: the tool refused the directory at mode 0755: {}",
            built.stderr
        );
        assert_eq!(mode_of(&judged), opened, "{case}: {}", built.stderr);
        let line = std::format!(
            "install.sh: {} has a mode that lets its group or others write it",
            judged.display()
        );
        assert!(!built.success, "{case}: the build exited 0");
        assert!(built.stderr.contains(&line), "{case}: {}", built.stderr);
        let held = entries(&judged);
        assert!(held.is_empty(), "{case}: judged holds {held:?}");
        assert_eq!(built.inputs, None, "{case}: the build recorded its inputs");
    }
}

#[test]
fn the_build_refuses_a_judged_directory_it_can_no_longer_list() {
    let tree = Tree::new("install-unlisted");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let dir = root.join("case");
    let judged = dir.join("judged");
    std::fs::create_dir_all(&judged).unwrap();
    let during = ": > \"$TMPDIR/words/judged/stale\"\nchmod 0300 \"$TMPDIR/words/judged\"\n";
    std::fs::write(dir.join("during"), during).unwrap();
    let built = built_at(root, &dir, &judged, None);
    let as_root = std::fs::read_dir(&judged).is_ok();
    set_mode(&judged, 0o700);
    if unlisted(root, &built.stderr) {
        return;
    }
    let reason = match as_root {
        true => "holds an entry made after the build judged it empty",
        false => "cannot be listed, so the build cannot tell that it still holds no entry",
    };
    let line = std::format!("install.sh: {} {reason}", judged.display());
    assert!(!built.success, "the build exited 0");
    assert!(built.stderr.contains(&line), "{}", built.stderr);
    assert_eq!(entries(&judged), ["stale"], "{}", built.stderr);
}

#[test]
fn the_build_resolves_a_relative_tmpdir_against_its_caller_s_directory() {
    let tree = Tree::new("install-relative-tmpdir");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let dir = root.join("case");
    std::fs::create_dir(&dir).unwrap();
    let start = Start {
        variables: &[("TMPDIR", root.file_name().unwrap())],
        directory: root.parent(),
        ..Start::plain()
    };
    let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
    if unlisted(root, &built.stderr) {
        return;
    }
    assert!(
        dir.join("prefix/lib/libspdk_stub.a").is_file(),
        "the prefix holds no archive: {}",
        built.stderr
    );
    assert!(built.inputs.is_some(), "{}", built.stderr);
}

#[test]
fn the_header_digest_stops_where_its_sort_fails() {
    let tree = Tree::new("header-digest-sort");
    let root = &tree.0;
    let (krate, stub, include) = (root.join("crate"), root.join("stub"), root.join("include"));
    for dir in [&krate.join("native"), &stub, &include] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(krate.join("native/bindings.h"), "").unwrap();
    std::fs::write(include.join("a.h"), "int a;\n").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/header-digest.sh");
    std::fs::copy(script, krate.join("native/header-digest.sh")).unwrap();
    let named = std::format!(
        "{GCC}echo 'x: native/bindings.h {}/a.h'\n",
        include.display()
    );
    executable(&stub, "cc", &named);
    let path = std::env::join_paths(
        std::iter::once(stub.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let digest = || {
        Command::new("bash")
            .arg("native/header-digest.sh")
            .arg(&include)
            .current_dir(&krate)
            .env_remove("CDPATH")
            .env_remove("BASH_ENV")
            .env("PATH", &path)
            .output()
            .unwrap()
    };
    let sorted = digest();
    let stdout = String::from_utf8(sorted.stdout).unwrap();
    assert!(
        sorted.status.success() && one_digest(&stdout, 64),
        "{stdout:?}"
    );
    executable(&stub, "sort", "exit 1\n");
    let failed = digest();
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert_eq!(failed.status.code(), Some(1), "{stderr}");
    assert!(
        failed.stdout.is_empty(),
        "the run whose sort failed printed a digest"
    );
    assert!(
        stderr.contains("header-digest.sh: sorting the header names failed"),
        "{stderr}"
    );
}

#[test]
fn measure_exits_nonzero_where_a_patch_or_the_build_inputs_cannot_be_read() {
    let tree = Tree::new("install-failed-reads");
    let root = &tree.0;
    let (krate, install) = (root.join("top/crates/spdk-sys"), root.join("install"));
    std::fs::create_dir_all(krate.join("native/patches")).unwrap();
    std::fs::copy(script(), krate.join("native/install.sh")).unwrap();
    linked_launcher(&root.join("top"));
    std::fs::write(krate.join("native/patches/0001-a.patch"), "--- a\n+++ b\n").unwrap();
    std::fs::create_dir(&install).unwrap();
    stand_in_install(&install);
    let measure = || {
        Command::new("bash")
            .arg(krate.join("native/install.sh"))
            .arg("measure")
            .args([
                install.join("lib"),
                install.join("include"),
                install.clone(),
            ])
            .output()
            .unwrap()
    };
    let refused = |reason: &str| {
        let failed = measure();
        let stderr = String::from_utf8_lossy(&failed.stderr);
        assert!(!failed.status.success(), "{reason}: measure exited 0");
        assert!(
            failed.stdout.is_empty(),
            "{reason}: measure printed a lineage"
        );
        assert!(stderr.contains(reason), "{stderr}");
    };
    let whole = measure();
    let stderr = String::from_utf8_lossy(&whole.stderr);
    assert!(whole.status.success(), "{stderr}");
    let lineage = String::from_utf8_lossy(&whole.stdout);
    assert!(
        lineage.contains("\nBuild inputs: unrecorded\n"),
        "an install whose listing holds no `share` records no build inputs: {lineage}"
    );
    let unread = krate.join("native/patches/0002-b.patch");
    std::fs::create_dir(&unread).unwrap();
    refused("install.sh: reading the patch set under ");
    std::fs::remove_dir(&unread).unwrap();
    // A `patches` that is a file holds no patch for the glob, and is no absent patch set.
    let (patches, aside) = (krate.join("native/patches"), krate.join("native/aside"));
    std::fs::rename(&patches, &aside).unwrap();
    std::fs::write(&patches, "").unwrap();
    refused("install.sh: reading the patch set under ");
    std::fs::remove_file(&patches).unwrap();
    std::fs::rename(&aside, &patches).unwrap();
    // A name on the way to `build-inputs.txt` of another kind is no absent file.
    let share = install.join("share");
    std::fs::write(&share, "").unwrap();
    refused("/share/spdk-sys/build-inputs.txt failed");
    std::fs::remove_file(&share).unwrap();
    let inputs = install.join("share/spdk-sys/build-inputs.txt");
    std::fs::create_dir_all(&inputs).unwrap();
    refused("/share/spdk-sys/build-inputs.txt failed");
    std::fs::remove_dir(&inputs).unwrap();
    std::fs::write(&inputs, "configure --without-shared\n").unwrap();
    set_mode(&inputs, 0);
    if std::fs::File::open(&inputs).is_ok() {
        std::eprintln!("skipped: this user reads a mode 0000 file, as root does");
        return;
    }
    refused("/share/spdk-sys/build-inputs.txt failed");
}

/// The line the tool's word `scratch` prints for a directory of the user's own whose group can
/// write it without the sticky bit.
fn open_scratch(directory: &Path) -> String {
    std::format!(
        "native-install: the scratch directory {} is writable by its group or by other users and \
         has no sticky bit",
        directory.display()
    )
}

/// `build` keeps the patch copy it applies, its stage and the `build.txt` it hands to `record` in
/// a tree `mktemp -d` makes under `TMPDIR`, and opens them again by name. In a `TMPDIR` of mode
/// 0775 another account of the group can rename that tree's entry, so `build` stops ahead of its
/// clone. The same directory with the sticky bit is the control: `build` reaches its clone.
#[test]
fn the_build_refuses_a_scratch_directory_whose_entries_another_account_can_rename() {
    let tree = Tree::new("install-open-scratch");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let (dir, open) = (root.join("case"), root.join("open"));
    for made in [&dir, &open] {
        std::fs::create_dir(made).unwrap();
    }
    set_mode(&open, 0o775);
    let start = Start {
        variables: &[("TMPDIR", open.as_os_str())],
        ..Start::plain()
    };
    let prefix = dir.join("prefix");
    let built = built_as(root, &dir, &prefix, None, &start);
    if unlisted(root, &built.stderr) {
        return;
    }
    let line = open_scratch(&open);
    assert!(!built.success, "the build exited 0");
    assert!(built.stderr.contains(&line), "{}", built.stderr);
    assert!(!built.cloned, "the refused build cloned: {}", built.stderr);
    assert!(
        entries(&open).is_empty() && !prefix.exists(),
        "the refused build made a directory: {}",
        built.stderr
    );
    set_mode(&open, 0o1775);
    let built = built_as(root, &dir, &prefix, None, &start);
    assert!(
        built.cloned,
        "the build under the sticky directory stopped ahead of its clone: {}",
        built.stderr
    );
}

/// `regenerate.sh` compiles two programs into its work directory and runs them from there, so it
/// stops ahead of that directory under a `TMPDIR` of mode 0775 and writes no record and no output.
#[test]
fn the_regeneration_refuses_a_scratch_directory_whose_entries_another_account_can_rename() {
    let tree = Tree::new("regenerate-open-scratch");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let (own, open) = (root.join("own"), root.join("open"));
    std::fs::create_dir(&open).unwrap();
    set_mode(&open, 0o775);
    let refused = regeneration(&own, &stub, &[("TMPDIR", open.as_os_str())]);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "the regeneration exited 0");
    assert!(stderr.contains(&open_scratch(&open)), "{stderr}");
    let written = generated(&own.join("crates/spdk-sys"));
    assert!(
        written.0.is_empty() && written.1.is_empty() && entries(&open).is_empty(),
        "the refused regeneration wrote {written:?}"
    );
}

/// `default_acl` gives `directory` a default ACL whose group entry holds write access, and
/// returns whether a directory a plain `mkdir` then makes there under a umask of 022 is writable
/// by its group. It returns false where `setfacl` is missing or the file system keeps no ACL.
fn default_acl(directory: &Path) -> bool {
    let granted = Command::new("setfacl")
        .args(["-d", "-m", "g::rwx"])
        .arg(directory)
        .output();
    if !granted.is_ok_and(|output| output.status.success()) {
        return false;
    }
    let probe = directory.join("probe");
    let made = Command::new("sh")
        .args(["-c", "umask 022 && mkdir -- \"$1\"", "sh"])
        .arg(&probe)
        .status()
        .unwrap();
    assert!(made.success(), "{}", probe.display());
    let inherited = mode_of(&probe) & 0o020 != 0;
    std::fs::remove_dir(&probe).unwrap();
    inherited
}

/// The tool's rule for a PREFIX that names no entry reads the parent's owner and mode. Under a
/// parent of mode 0755 whose default ACL gives its group write access, a plain `mkdir` makes a
/// last name that group can write, whatever the umask. `build` makes the name with the mode in
/// the creating call, so the directory it installs into, and `share` and `share/spdk-sys` in it,
/// give their group and others no write access. Under a `TMPDIR` with such a default ACL the
/// stand-in `make install` stages a `lib` and an archive that the group can write, and `build`
/// stops ahead of the copy with PREFIX not made.
#[test]
fn the_build_installs_into_no_directory_its_group_can_write_under_a_default_acl() {
    let tree = Tree::new("install-default-acl");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let (dir, parent) = (root.join("case"), root.join("case/parent"));
    std::fs::create_dir_all(&parent).unwrap();
    set_mode(&parent, 0o755);
    if !default_acl(&parent) {
        std::eprintln!("skipped: no default ACL gives a new directory group write access here");
        return;
    }
    let prefix = parent.join("leaf");
    let built = built_at(root, &dir, &prefix, None);
    if unlisted(root, &built.stderr) {
        return;
    }
    assert!(
        prefix.join("lib/libspdk_stub.a").is_file(),
        "the prefix holds no archive: {}",
        built.stderr
    );
    for made in [
        prefix.clone(),
        prefix.join("lib"),
        prefix.join("share"),
        prefix.join("share/spdk-sys"),
    ] {
        assert_eq!(
            mode_of(&made) & 0o022,
            0,
            "{} has mode {:o}: {}",
            made.display(),
            mode_of(&made),
            built.stderr
        );
    }
    let (second, scratch) = (root.join("second"), root.join("scratch"));
    for made in [&second, &scratch] {
        std::fs::create_dir(made).unwrap();
    }
    set_mode(&scratch, 0o755);
    assert!(default_acl(&scratch), "the second default ACL is set");
    // The stand-ins find their case's directory through the `words` of `TMPDIR`.
    std::os::unix::fs::symlink(&second, scratch.join("words")).unwrap();
    let start = Start {
        variables: &[("TMPDIR", scratch.as_os_str())],
        ..Start::plain()
    };
    let prefix = second.join("prefix");
    let built = built_as(root, &second, &prefix, None, &start);
    assert!(!built.success, "the build exited 0");
    assert!(
        built.stderr.contains(
            "install.sh: the stage holds an entry whose mode lets its group or others write it"
        ),
        "{}",
        built.stderr
    );
    assert!(
        !prefix.exists(),
        "the build made PREFIX ahead of the refusal: {}",
        built.stderr
    );
}

/// `build-inputs.txt` records the first line of the compiler's version. A compiler that exits
/// nonzero for `--version`, one that prints nothing and one whose first line is empty each stop
/// `build` ahead of its clone, with PREFIX not made.
#[test]
fn the_build_stops_before_git_clone_where_its_compiler_prints_no_version() {
    let tree = Tree::new("install-compiler-probe");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    executable(&stub, "failing", "echo 'stub failing 1.0'\nexit 1\n");
    executable(&stub, "silent", "exit 0\n");
    executable(&stub, "blank", "echo\necho 'stub blank 1.0'\n");
    for (compiler, reason) in [
        (
            "failing",
            "prints no version, which build-inputs.txt records",
        ),
        ("silent", "prints an empty first line for its version"),
        ("blank", "prints an empty first line for its version"),
    ] {
        let dir = root.join(compiler);
        std::fs::create_dir(&dir).unwrap();
        let start = Start {
            variables: &[("CC", OsStr::new(compiler))],
            ..Start::plain()
        };
        let prefix = dir.join("prefix");
        let built = built_as(root, &dir, &prefix, None, &start);
        if unlisted(root, &built.stderr) {
            return;
        }
        let line = std::format!("install.sh: the compiler {compiler} {reason}");
        assert!(!built.success, "{compiler}: the build exited 0");
        assert!(built.stderr.contains(&line), "{compiler}: {}", built.stderr);
        assert!(!built.cloned, "{compiler}: the build cloned");
        assert!(!prefix.exists(), "{compiler}: the build made PREFIX");
    }
}

/// `build` calls `measure` with `lib` and `include` from the directory it installed into. Bash's
/// plain `cd lib` enters the path it forms from the text of `PWD`, so once that directory was
/// renamed and another took its name, the archive lines would describe the other directory.
/// `measure` enters `lib` from the directory the process stands in: its `Archive` lines hold the
/// digests of the renamed directory's archives.
#[test]
fn measure_hashes_the_archives_of_the_directory_it_stands_in_behind_a_rename_of_that_directory() {
    let tree = Tree::new("install-renamed");
    let root = &tree.0;
    let (held, other, out) = (root.join("held"), root.join("other"), root.join("out"));
    for dir in [&held, &other, &out] {
        std::fs::create_dir(dir).unwrap();
    }
    let archives = stand_in_install(&held);
    let others = stand_in_install(&other);
    // The other directory's archives hold a second member, so each digest differs.
    std::fs::write(other.join("y.c"), "int y;\n").unwrap();
    let run = |command: &mut Command| assert!(command.status().unwrap().success());
    run(Command::new("cc")
        .arg("-c")
        .arg(other.join("y.c"))
        .arg("-o")
        .arg(other.join("y.o")));
    for archive in &others {
        run(Command::new("ar")
            .arg("rs")
            .arg(archive)
            .arg(other.join("y.o")));
    }
    let expected = digests(&archives);
    assert_ne!(expected, digests(&others), "the two installs differ");
    let steps = r#"source "$0" normalize && cd "$1/held" && mv "$1/held" "$1/moved" \
        && mv "$1/other" "$1/held" && measure lib include "$1/out""#;
    let measured = Command::new("bash")
        .args(["-c", steps])
        .arg(script())
        .arg(root)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&measured.stderr);
    assert!(measured.status.success(), "{stderr}");
    let lineage = String::from_utf8(measured.stdout).unwrap();
    for (name, digest) in expected {
        let line = std::format!("Archive: {digest}  {name}\n");
        assert!(lineage.contains(&line), "no {line:?} in {lineage}");
    }
}

/// A `GLOBIGNORE` that the caller's `BASH_ENV` file sets removes each matching name from a glob
/// of the script. `measure` lists every archive of `LIBDIR` under such a file.
#[test]
fn measure_lists_every_archive_under_a_globignore_of_its_caller_s_start_up_file() {
    let tree = Tree::new("install-globignore");
    let root = &tree.0;
    let install = root.join("install");
    std::fs::create_dir(&install).unwrap();
    let archives = stand_in_install(&install);
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "GLOBIGNORE=librte_eal.a\n").unwrap();
    let measured = Command::new("bash")
        .arg(script())
        .arg("measure")
        .args([
            install.join("lib"),
            install.join("include"),
            install.clone(),
        ])
        .env("BASH_ENV", &startup)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&measured.stderr);
    assert!(measured.status.success(), "{stderr}");
    let lineage = String::from_utf8(measured.stdout).unwrap();
    for (name, digest) in digests(&archives) {
        let line = std::format!("Archive: {digest}  {name}\n");
        assert!(lineage.contains(&line), "no {line:?} in {lineage}");
    }
}

/// The build test uses `HOMES_LAUNCHER` to observe which toolchain homes each invocation inherits.
const HOMES_LAUNCHER: &str = "printf '%s\\n' \"${RUSTUP_HOME-} ${CARGO_HOME-}\" >> \"$REPLIES/started\"\n\
    case $2 in\n  \
    prefix) printf '%s\\ndirectory %s\\n' \"$3\" \"$(stat -c '%d %i' -- \"$3\")\" ;;\n  \
    identity) stat -L -c '%d %i' -- \"$3\" ;;\n  \
    cleared) shift 3; exec env -i PATH=\"$PATH\" HOME=\"$HOME\" TMPDIR=\"$TMPDIR\" \"$@\" ;;\n\
    esac\n";

#[test]
fn the_build_resolves_its_caller_s_relative_homes_against_the_caller_s_directory() {
    let tree = Tree::new("install-relative-homes");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, HONORING_CONFIGURE, HONORING_MAKE);
    let copy = under_a_stand_in_launcher(root);
    executable(&root.join("checkout/scripts"), "tool.sh", HOMES_LAUNCHER);
    let (dir, caller, replies) = (root.join("case"), root.join("caller"), root.join("replies"));
    for made in [&dir, &caller, &replies, &dir.join("prefix")] {
        std::fs::create_dir(made).unwrap();
    }
    if !in_list(root) {
        return;
    }
    let start = Start {
        script: copy,
        variables: &[
            ("REPLIES", replies.as_os_str()),
            ("RUSTUP_HOME", OsStr::new("rustup-home")),
            ("CARGO_HOME", OsStr::new("cargo-home")),
        ],
        directory: Some(&caller),
    };
    let built = built_as(root, &dir, &dir.join("prefix"), None, &start);
    assert!(
        dir.join("prefix/lib/libspdk_stub.a").is_file(),
        "the prefix holds no archive: {}",
        built.stderr
    );
    let started = std::fs::read_to_string(replies.join("started")).unwrap();
    let line = std::format!("{0}/rustup-home {0}/cargo-home", caller.display());
    let others: Vec<&str> = started.lines().filter(|seen| *seen != line).collect();
    assert!(others.is_empty(), "a start saw {others:?}, not {line}");
    assert!(
        started.lines().count() >= 8,
        "the launcher started from the crate, the clone and the install: {started}"
    );
}

#[test]
fn the_regeneration_stops_at_an_install_record_it_cannot_read_whichever_record_names_the_output() {
    let tree = Tree::new("regenerate-unread-record");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let (records, outputs) = generated(&krate);
    assert!(records.len() == 1 && outputs.len() == 1, "{records:?}");
    let unread = krate.join("src/generated/installs/unread");
    std::fs::write(&unread, "Output: elsewhere\n").unwrap();
    set_mode(&unread, 0);
    if std::fs::File::open(&unread).is_ok() {
        std::eprintln!("skipped: this user reads a mode 0000 file, as root does");
        return;
    }
    let refused = regeneration(&own, &stub, &[]);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success(),
        "the regeneration exited 0 beside a record it cannot read"
    );
    assert!(
        stderr.contains("regenerate.sh: reading the install records failed"),
        "{stderr}"
    );
    std::fs::remove_file(&unread).unwrap();
    assert_eq!(generated(&krate).1, outputs, "the sweep removed an output");
}

#[test]
fn the_regeneration_stops_at_an_installs_directory_it_cannot_list_under_a_caller_s_nullglob() {
    let tree = Tree::new("regenerate-unlisted");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let outputs = output_names(&krate);
    assert_eq!(outputs.len(), 1, "{outputs:?}");
    let installs = krate.join("src/generated/installs");
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "shopt -s nullglob\n").unwrap();
    set_mode(&installs, 0o300);
    let listed = std::fs::read_dir(&installs).is_ok();
    let refused = regeneration(&own, &stub, &[("BASH_ENV", startup.as_os_str())]);
    set_mode(&installs, 0o700);
    if listed {
        std::eprintln!("skipped: this user lists a mode 0300 directory, as root does");
        return;
    }
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(
        output_names(&krate),
        outputs,
        "the sweep removed an output beside an installs directory it cannot list: {stderr}"
    );
    assert!(
        !refused.status.success(),
        "the regeneration exited 0 beside an installs directory it cannot list"
    );
    assert!(
        stderr.contains("installs cannot be listed, so every output stays"),
        "{stderr}"
    );
}

fn planted_output(tree_of: &Path, name: &str) {
    let output = tree_of.join(OUTPUTS).join(name);
    std::fs::create_dir(&output).unwrap();
    for file in ["bindings.rs", "layout.inc", "layout_table.rs"] {
        std::fs::write(output.join(file), std::format!("{file} of {name}\n")).unwrap();
    }
}

fn recording_flock(stub: &Path) {
    executable(
        stub,
        "flock",
        "here=$(dirname \"$0\")\necho \"$*\" >> \"$here/flock.asked\"\nPATH=${PATH#\"$here\":}\n\
         [[ $(command -v flock) != \"$0\" ]] || exit 97\nflock \"$@\" || exit\n\
         echo held >> \"$here/flock.held\"\n",
    );
}

fn lock_file(tree: &Path) -> std::fs::File {
    let mut options = std::fs::File::options();
    options.read(true).write(true).create(true).truncate(false);
    options.open(tree.join(LOCK)).unwrap()
}

fn started(mut command: Command) -> std::process::Child {
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.spawn().unwrap()
}

fn waits_at_the_lock(child: &mut std::process::Child, stub: &Path) -> bool {
    use std::time::{Duration, Instant};
    let limit = Instant::now() + Duration::from_secs(300);
    while !stub.join("flock.asked").exists() {
        if child.try_wait().unwrap().is_some() {
            return false;
        }
        assert!(Instant::now() < limit, "the script runs past 300 seconds");
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(500));
    !stub.join("flock.held").exists() && child.try_wait().unwrap().is_none()
}

fn ended(child: std::process::Child) -> (bool, String) {
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.success(), stderr)
}

/// The writer still holds the lock after copying its output. It stages its record outside
/// `installs` before renaming it into place. A regeneration started in that state waits at the
/// lock, and its sweep keeps the output the renamed record names.
#[test]
fn the_sweep_waits_for_a_writer_s_rename_and_keeps_the_output_its_record_names() {
    let tree = Tree::new("regenerate-second-writer");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let (records, outputs) = generated(&krate);
    assert!(records.len() == 1 && outputs.len() == 1, "{records:?}");
    let first = outputs.first().unwrap().clone();
    let tree_of = krate.join("src/generated");
    let (second, unnamed) = ("5ec05ec05ec05ec0", "0ddba110ddba1100");
    for name in [second, unnamed] {
        planted_output(&tree_of, name);
    }
    let pending = tree_of.join("record.second");
    let text =
        std::format!("Target: second. Flags: -Inative\nHeader digest: 1\nOutput: {second}\n");
    std::fs::write(&pending, text).unwrap();
    let held = lock_file(&tree_of);
    held.lock().unwrap();
    recording_flock(&stub);
    executable(
        &stub,
        "rm",
        "here=$(dirname \"$0\")\nPATH=${PATH#\"$here\":}\n\
         [[ $(command -v rm) != \"$0\" ]] || exit 97\n\
         case \"$*\" in *src/generated/outputs/*)\n\
         if flock -n src/generated/lock true; then echo free; else echo held; fi \
         >> \"$here/rm.lock\" ;;\nesac\nexec rm \"$@\"\n",
    );
    let mut sweep = started(regenerating(&own, &stub, &[]));
    let waited = waits_at_the_lock(&mut sweep, &stub);
    std::fs::rename(&pending, tree_of.join("installs/second")).unwrap();
    drop(held);
    let (passed, stderr) = ended(sweep);
    assert!(passed, "{stderr}");
    let standing = generated(&krate).1;
    assert!(
        standing.contains(second),
        "the sweep removed the output {second}, which the second writer's record names: \
         {standing:?}"
    );
    assert!(waited, "the sweep ran while the case held the lock");
    assert_eq!(standing, BTreeSet::from([first, second.to_string()]));
    let locked = std::fs::read_to_string(stub.join("rm.lock")).unwrap_or_default();
    assert_eq!(
        locked, "held\n",
        "(what a second open of the lock read at each removal of an output): the sweep's one \
         removal, of {unnamed}, runs while the script holds the lock"
    );
}

/// The reader holds the shared lock between its read of the records and its read of the
/// selected output. A regeneration that gives the record another output waits at the lock, so
/// the first output stands at the reader's second read.
#[test]
fn the_sweep_waits_for_a_reader_and_the_reader_s_output_stands_at_its_second_read() {
    let tree = Tree::new("regenerate-reader");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let tree_of = krate.join("src/generated");
    let reading = shared(&tree_of, LOCK_WAIT).unwrap();
    let read = recorded(&tree_of).unwrap();
    let [install] = read.as_slice() else {
        std::panic!("{read:?}")
    };
    let output = tree_of.join(OUTPUTS).join(&install.output);
    std::fs::write(krate.join("native/bindings.h"), "int changed;\n").unwrap();
    recording_flock(&stub);
    let mut sweep = started(regenerating(&own, &stub, &[]));
    let waited = waits_at_the_lock(&mut sweep, &stub);
    let second = std::fs::read(output.join("bindings.rs"));
    drop(reading);
    let (passed, stderr) = ended(sweep);
    assert!(passed, "{stderr}");
    assert!(
        second.is_ok(),
        "the sweep removed {} between the reader's two reads: {second:?}",
        output.display()
    );
    assert!(waited, "the sweep ran while the reader held the lock");
    assert!(
        !output.exists(),
        "the sweep keeps {} behind the reader's release",
        output.display()
    );
}

fn output_names(krate: &Path) -> BTreeSet<String> {
    std::fs::read_dir(krate.join("src/generated").join(OUTPUTS))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn the_sweep_keeps_the_output_the_build_script_s_parse_reads_from_each_record() {
    let tree = Tree::new("regenerate-output-line");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let (records, outputs) = generated(&krate);
    assert!(records.len() == 1 && outputs.len() == 1, "{records:?}");
    let (own_record, first) = (records.keys().next().unwrap(), outputs.first().unwrap());
    let tree_of = krate.join("src/generated");
    let head = "Flags: -Inative\nHeader digest: 1\n";
    let ended_by_both = head.replace('\n', "\r\n");
    let rows = [
        (
            "both",
            std::format!("Target: both. {ended_by_both}Output: 1111111111111111\r\n"),
            "1111111111111111",
        ),
        (
            ".hidden",
            std::format!("Target: hidden. {head}Output: 2222222222222222\n"),
            "2222222222222222",
        ),
        (
            "unended",
            std::format!("Target: unended. {head}Output: 3333333333333333"),
            "3333333333333333",
        ),
        (
            "lower",
            std::format!("Target: lower. {head}Output: aaaaaaaaaaaaaaaa\n"),
            "aaaaaaaaaaaaaaaa",
        ),
    ];
    for (name, text, output) in &rows {
        std::fs::write(tree_of.join("installs").join(name), text).unwrap();
        planted_output(&tree_of, output);
    }
    planted_output(&tree_of, "4444444444444444");
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "shopt -s nocasematch\n").unwrap();
    regenerated(&own, &stub, &[("BASH_ENV", startup.as_os_str())]);
    let standing = output_names(&krate);
    let mut named: BTreeMap<String, String> = rows
        .iter()
        .map(|(name, _, output)| (name.to_string(), output.to_string()))
        .collect();
    named.insert(own_record.clone(), first.clone());
    let read: BTreeMap<String, String> = recorded(&tree_of)
        .unwrap()
        .into_iter()
        .map(|install| (name(&install), install.output))
        .collect();
    assert_eq!(read, named, "the build script's parse");
    assert_eq!(
        standing,
        named.into_values().collect(),
        "the sweep keeps the outputs the build script's parse names and no other"
    );
}

#[test]
fn the_regeneration_stops_at_a_record_whose_output_line_two_readers_could_read_apart() {
    let tree = Tree::new("regenerate-refused-record");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let tree_of = krate.join("src/generated");
    let head = "Flags: -Inative\nHeader digest: 1\n";
    let kept = "6666666666666666";
    let other = "7777777777777777";
    let rows = [
        ("cut", std::format!("Target: r. {head}"), None),
        ("empty", std::format!("Target: r. {head}Output: \n"), None),
        (
            "twice",
            std::format!("Target: r. {head}Output: {other}\nOutput: {kept}\n"),
            Some(other),
        ),
        (
            "spaced",
            std::format!("Target: r. {head}Output: 7777 7777\nOutput: {kept}\n"),
            None,
        ),
        (
            "dotted",
            std::format!("Target: r. {head}Output: ./{kept}\n"),
            None,
        ),
        (
            "slashed",
            std::format!("Target: r. {head}Output: {kept}/\n"),
            None,
        ),
        (
            "upper",
            std::format!("Target: r. {head}Output: ABCDEFABCDEFABCD\n"),
            None,
        ),
        // The build script's parse refuses this record by its target line, which holds the
        // carriage return.
        (
            "inside",
            std::format!("Target: r.\rOutput: {kept}\n{head}Output: {other}\n"),
            None,
        ),
        // The carriage return stands inside the header digest's line, so the target line holds
        // its form: the build script's parse names the output of the line that opens with
        // `Output: `, and no output that stands behind a carriage return inside a line.
        (
            "within",
            std::format!(
                "Target: r. Flags: -Inative\nHeader digest: 1\rOutput: {kept}\nOutput: {other}\n"
            ),
            Some(other),
        ),
        (
            "unended",
            std::format!("Target: r. {head}Output: {kept}\r"),
            None,
        ),
        (
            "trailing",
            std::format!("Target: r. {head}Output: {kept}\nOutput: \n"),
            Some(kept),
        ),
        (
            "parent",
            std::format!("Target: r. {head}Output: ../{kept}\n"),
            None,
        ),
        (
            "absolute",
            std::format!("Target: r. {head}Output: /{kept}\n"),
            None,
        ),
    ];
    let mut expected = output_names(&krate);
    expected.insert(kept.to_string());
    let mut passed_over = Vec::new();
    for (name, text, read) in &rows {
        if !tree_of.join(OUTPUTS).join(kept).exists() {
            planted_output(&tree_of, kept);
        }
        let record = tree_of.join("installs").join(name);
        std::fs::write(&record, text).unwrap();
        let answered = recorded(&tree_of)
            .map(|read| read.into_iter().find(|install| install.record == record))
            .map(|install| install.map(|install| install.output))
            .map_err(|error| error.to_string());
        let parsed = match (read, &answered) {
            (Some(output), Ok(Some(name))) => name == output,
            (None, Err(reason)) => reason.contains(&record.display().to_string()),
            _ => false,
        };
        assert!(
            parsed,
            "{name}: the build script's parse answers {answered:?}, not {read:?}"
        );
        let refused = regeneration(&own, &stub, &[]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let line = std::format!("installs/{name} names no output, so every output stays");
        let stopped = !refused.status.success() && stderr.contains(&line);
        if !stopped || output_names(&krate) != expected {
            passed_over.push(*name);
        }
        std::fs::remove_file(&record).unwrap();
    }
    assert!(
        passed_over.is_empty(),
        "the sweep ran beside the records {passed_over:?}"
    );
}

#[test]
fn a_fifo_among_the_install_records_stops_the_build_s_read_and_the_sweep_without_a_wait() {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let tree = Tree::new("regenerate-fifo");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    regenerated(&own, &stub, &[]);
    let tree_of = krate.join("src/generated");
    planted_output(&tree_of, "0ddba110ddba1100");
    let outputs = output_names(&krate);
    let fifo = tree_of.join("installs/fifo");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success(), "mkfifo {}", fifo.display());
    let (sender, receiver) = std::sync::mpsc::channel();
    let read_from = tree_of.clone();
    std::thread::spawn(move || {
        let read = recorded(&read_from)
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        let _ = sender.send(read);
    });
    let read = receiver.recv_timeout(Duration::from_secs(20));
    let mut sweep = started(regenerating(&own, &stub, &[]));
    let limit = Instant::now() + Duration::from_secs(60);
    let mut prompt = true;
    while sweep.try_wait().unwrap().is_none() {
        if Instant::now() > limit {
            prompt = false;
            let mut released = std::fs::File::options();
            let _ = released.write(true).custom_flags(0o4000).open(&fifo);
            sweep.kill().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (passed, stderr) = ended(sweep);
    let mut released = std::fs::File::options();
    let _ = released.write(true).custom_flags(0o4000).open(&fifo);
    let irregular = std::format!("{} is no regular file", fifo.display());
    assert_eq!(
        read,
        Ok(Err((std::io::ErrorKind::InvalidData, irregular))),
        "the build script's read of the records"
    );
    assert!(prompt, "the sweep waits at the FIFO with the lock held");
    assert!(
        !passed && stderr.contains("installs/fifo is no regular file, so every output stays"),
        "{stderr}"
    );
    assert_eq!(output_names(&krate), outputs, "the sweep removed an output");
    assert!(
        lock_file(&tree_of).try_lock().is_ok(),
        "the sweep left the lock held"
    );
}

#[test]
fn the_compile_reads_the_build_s_copy_of_an_output_the_sweep_removed_behind_the_script() {
    let tree = Tree::new("build-copy");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let krate = own.join("crates/spdk-sys");
    std::fs::create_dir(krate.join("native/patches")).unwrap();
    regenerated(&own, &stub, &[]);
    let (records, outputs) = generated(&krate);
    assert!(records.len() == 1 && outputs.len() == 1, "{records:?}");
    let (record, first) = (records.keys().next().unwrap(), outputs.first().unwrap());
    let selected = krate.join("src/generated").join(OUTPUTS).join(first);
    let files = ["bindings.rs", "layout.inc", "layout_table.rs"];
    let chosen = files.map(|name| std::fs::read(selected.join(name)).ok());
    let [Some(bindings), Some(layout), Some(table)] = &chosen else {
        std::panic!("the selected output lacks a file: {chosen:?}")
    };
    assert!(
        !layout.is_empty() && !table.is_empty() && layout != table && layout != bindings,
        "the fixture's layout files hold bytes of their own"
    );
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    let target = std::format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let script = || {
        let run = Command::new(build_script())
            .current_dir(&krate)
            .env("CARGO_MANIFEST_DIR", &krate)
            .env("OUT_DIR", &out)
            .env("SPDK_SYS_BINDINGS_ONLY", record)
            .env("TARGET", &target)
            .env("HOST", "elsewhere")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        let stdout = String::from_utf8(run.stdout).unwrap();
        let handed = stdout
            .lines()
            .find_map(|line| line.strip_prefix("cargo::rustc-env=SPDK_SYS_GENERATED="))
            .map(PathBuf::from);
        (run.status.success(), stdout, stderr, handed)
    };
    let (passed, stdout, stderr, handed) = script();
    assert!(passed, "{stderr}");
    let handed = handed.unwrap();
    let generated = krate.join("src/generated");
    let inputs = [
        "src/generated".to_string(),
        generated.join("installs").display().to_string(),
        generated
            .join("installs")
            .join(record)
            .display()
            .to_string(),
        selected.join("bindings.rs").display().to_string(),
        selected.join("layout.inc").display().to_string(),
        selected.join("layout_table.rs").display().to_string(),
    ];
    for input in &inputs {
        let line = std::format!("cargo::rerun-if-changed={input}");
        assert!(
            stdout.lines().any(|printed| printed == line),
            "the script names {input} as a rerun input: {stdout}"
        );
    }
    let copied = || files.map(|name| std::fs::read(handed.join(name)).ok());
    assert_eq!(
        copied(),
        chosen,
        "the copy holds the selected output's files"
    );
    let (table, aside) = (
        selected.join("layout_table.rs"),
        root.join("layout_table.rs"),
    );
    std::fs::rename(&table, &aside).unwrap();
    std::fs::write(selected.join("bindings.rs"), "other bindings\n").unwrap();
    let (passed, _, stderr, again) = script();
    let named = std::format!("copying {}", table.display());
    assert!(
        !passed && again.is_none() && stderr.contains(&named),
        "an output short of a file: {again:?} {stderr}"
    );
    assert_eq!(
        copied(),
        chosen,
        "a refused selection leaves the published copy whole"
    );
    std::fs::rename(&aside, &table).unwrap();
    std::fs::write(selected.join("bindings.rs"), bindings).unwrap();
    std::fs::write(krate.join("native/bindings.h"), "int changed;\n").unwrap();
    regenerated(&own, &stub, &[]);
    assert!(!selected.exists(), "the sweep keeps the first output");
    let source = root.join("reads.rs");
    let text = "include!(concat!(env!(\"SPDK_SYS_GENERATED\"), \"/bindings.rs\"));\n";
    std::fs::write(&source, text).unwrap();
    let compiled = Command::new(env!("SPDK_SYS_RUSTC"))
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit",
            "metadata",
        ])
        .arg("--out-dir")
        .arg(&out)
        .arg(&source)
        .env("SPDK_SYS_GENERATED", &handed)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "the compile reads {}: {}",
        handed.display(),
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        copied(),
        chosen,
        "the handed files are the ones selected ahead of the sweep"
    );
    let (passed, _, stderr, again) = script();
    assert!(
        passed && again.as_ref() == Some(&handed),
        "a second build into one OUT_DIR: {again:?} {stderr}"
    );
    let names = output_names(&krate);
    let named = names.first().expect("the second regeneration's output");
    let second = generated.join(OUTPUTS).join(named);
    let renewed = files.map(|name| std::fs::read(second.join(name)).ok());
    assert_ne!(renewed, chosen, "the record names another output");
    assert_eq!(
        copied(),
        renewed,
        "a second build replaces the copy with the output the record names now"
    );
}

#[test]
fn a_reader_locks_a_read_only_file_beside_a_reader_and_stops_at_a_writer_s_lock() {
    use std::io::ErrorKind;
    use std::time::Duration;
    let tree = Tree::new("reader-lock");
    let root = &tree.0;
    let absent = shared(root, Duration::ZERO).unwrap_err();
    assert_eq!(absent.kind(), ErrorKind::NotFound, "{absent}");
    assert!(!root.join(LOCK).exists(), "the reader created the file");
    let writer = lock_file(root);
    set_mode(&root.join(LOCK), 0o444);
    let first = shared(root, Duration::ZERO).unwrap();
    assert!(
        std::io::Write::write(&mut &first, b"x").is_err(),
        "the reader's descriptor takes a write"
    );
    let beside = shared(root, Duration::ZERO).unwrap();
    drop((first, beside));
    writer.lock().unwrap();
    let asked = std::time::Instant::now();
    let refused = shared(root, Duration::from_millis(50)).unwrap_err();
    assert!(
        asked.elapsed() >= Duration::from_millis(50),
        "the reader stopped ahead of its wait"
    );
    assert_eq!(refused.kind(), ErrorKind::TimedOut, "{refused}");
    assert!(refused.to_string().contains("after 50ms"), "{refused}");
    drop(writer);
    let other = root.join("other");
    std::fs::create_dir_all(other.join(LOCK)).unwrap();
    let refused = shared(&other, Duration::ZERO).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{refused}");
}

#[test]
fn record_waits_for_the_lock_and_leaves_a_record_that_changed_while_it_ran() {
    let tree = Tree::new("record-lock");
    let root = &tree.0;
    let (stub, prefix) = (root.join("stub"), root.join("prefix"));
    let krate = root.join("own/crates/spdk-sys");
    let tree_of = krate.join("src/generated");
    for dir in [&stub, &prefix.join("include"), &tree_of.join("installs")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::create_dir_all(prefix.join("share/spdk-sys")).unwrap();
    crate_copy(&krate);
    executable(
        &stub,
        "pkg-config",
        r#"prefix=$(cd "${0%/*}/../prefix" && pwd) || exit
case "$*" in
  --cflags*) echo "-I$prefix/include -include rte_config.h -mcpu=stand-in" ;;
  --variable=includedir*) echo "$prefix/include" ;;
  --variable=prefix*) echo "$prefix" ;;
  --static*) echo -lrte_eal ;;
esac
"#,
    );
    let digest = "d".repeat(64);
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let answers = std::format!(
        "case \"$1\" in\n  digest-prefixes) [[ -z ${{EARLY-}} ]] || cp -- \"$EARLY\" \"$LIVE\"; \
         echo raw ;;\n  cleared) echo {digest} ;;\n  answer | header-digest | named-output | target-line) exec \
         bash {launcher:?} native-install \"$@\" ;;\nesac\n"
    );
    executable(&stub, "tool", &answers);
    let source = std::format!(
        "Source: SPDK {} DPDK {}",
        pinned("SPDK_COMMIT"),
        pinned("DPDK_COMMIT")
    );
    let patches = std::format!("Patches: {}", "a".repeat(64));
    let measured = std::format!("{patches}\nBuild inputs: {}\n", "b".repeat(64));
    let build = std::format!("{source}\n{measured}");
    std::fs::write(prefix.join("share/spdk-sys/build.txt"), build).unwrap();
    let target = std::format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let install = tree_of
        .join("installs")
        .join(std::format!("{target}-stand-in"));
    let head = std::format!(
        "Target: {target}. Flags: -I{}/include -include rte_config.h -mcpu=stand-in -Inative\n\
         Header digest: {digest}\n",
        prefix.display()
    );
    let first = std::format!("{head}Output: 1111111111111111\n");
    let second = std::format!("{head}Output: 2222222222222222\n");
    std::fs::write(&install, &first).unwrap();
    let record = |swap: Option<&Path>, early: Option<&Path>| {
        let mut command = bash(&stub);
        let words = r#"source "$0" normalize && TOOL=(tool) && measure() { [[ -z ${SWAP-} ]] || cp -- "$SWAP" "$install"; printf '%s' "$MEASURED"; } && record "$1""#;
        command
            .args(["-c", words])
            .arg(krate.join("native/install.sh"))
            .arg(&prefix)
            .env("LIVE", &install)
            .env("MEASURED", &measured);
        if let Some(swap) = swap {
            command.env("SWAP", swap);
        }
        if let Some(early) = early {
            command.env("EARLY", early);
        }
        started(command)
    };
    let held = lock_file(&tree_of);
    held.lock().unwrap();
    recording_flock(&stub);
    let mut writer = record(None, None);
    let waited = waits_at_the_lock(&mut writer, &stub);
    let renamed = tree_of.join("record.second");
    std::fs::write(&renamed, &second).unwrap();
    std::fs::rename(&renamed, &install).unwrap();
    drop(held);
    let (passed, stderr) = ended(writer);
    assert!(
        waited,
        "record replaced {} while the case held the lock: {stderr}",
        install.display()
    );
    assert!(!passed, "record exited 0 over a record that changed");
    assert!(stderr.contains("changed while record ran"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&install).unwrap(), second);
    let (passed, stderr) = ended(record(None, None));
    assert!(passed, "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&install).unwrap(),
        std::format!("{second}{source}\n{patches}\n")
    );
    std::fs::write(&install, &second).unwrap();
    let other = second.replace(&digest, &"e".repeat(64));
    let swap = root.join("swap");
    std::fs::write(&swap, &other).unwrap();
    let (passed, stderr) = ended(record(Some(&swap), None));
    assert!(
        !passed && stderr.contains("changed while record ran"),
        "record wrote a lineage to a record replaced during its measurement: {stderr}"
    );
    assert_eq!(std::fs::read_to_string(&install).unwrap(), other);
    std::fs::write(&install, &second).unwrap();
    let (passed, stderr) = ended(record(None, Some(&swap)));
    assert!(
        !passed && stderr.contains("changed while record ran"),
        "record read its header digest from a record exchanged behind its read of the target \
         line: {stderr}"
    );
    assert_eq!(std::fs::read_to_string(&install).unwrap(), other);
    let unended = std::format!("{head}Output: 1111111111111111\r");
    let returned =
        std::format!("{head}Output: 1111111111111111\nSource: s\rOutput: 2222222222222222\n");
    for text in [&unended, &returned] {
        std::fs::write(&install, text).unwrap();
        let (passed, stderr) = ended(record(None, None));
        assert!(
            !passed && stderr.contains("is no install record: a record holds one"),
            "record wrote to a record with a carriage return ahead of no line feed: {stderr}"
        );
        assert_eq!(&std::fs::read_to_string(&install).unwrap(), text);
    }
}

/// bindgen reads `BINDGEN_EXTRA_CLANG_ARGS_<target>` for the target `TARGET` names, and the
/// environment can hold that name with the target's hyphens, which Bash cannot unset. The
/// regeneration starts `bindgen` without `TARGET`. It makes a relative `TMPDIR` absolute against
/// its caller's directory, so its work directory stands there and is gone at its end.
#[test]
fn the_regeneration_starts_bindgen_without_a_target_and_keeps_a_relative_tmpdir_of_its_caller() {
    let tree = Tree::new("regenerate-target");
    let root = &tree.0;
    let stub = regeneration_tree(root, &["own"]);
    let own = root.join("own");
    let bindgen = std::fs::read_to_string(stub.join("bindgen")).unwrap();
    let (line, rest) = bindgen.split_once('\n').unwrap();
    let recording = std::format!(
        "{line}\n[ \"${{1:-}}\" = --version ] || printf '%s\\n' \"${{TARGET-unset}}\" \
         > \"$(dirname \"$0\")/target\"\n{rest}"
    );
    std::fs::write(stub.join("bindgen"), recording).unwrap();
    std::fs::create_dir(own.join("relative-tmp")).unwrap();
    let hyphenated = "BINDGEN_EXTRA_CLANG_ARGS_aarch64-unknown-linux-gnu";
    regenerated(
        &own,
        &stub,
        &[
            ("TARGET", OsStr::new("aarch64-unknown-linux-gnu")),
            (hyphenated, OsStr::new("-I/elsewhere")),
            ("TMPDIR", OsStr::new("relative-tmp")),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(stub.join("target")).unwrap(),
        "unset\n",
        "bindgen started under the caller's TARGET"
    );
    assert!(
        entries(&own.join("relative-tmp")).is_empty(),
        "the work directory stood under the caller's TMPDIR and is removed"
    );
    assert!(
        !own.join("crates/spdk-sys/relative-tmp").exists(),
        "the regeneration resolved TMPDIR against its own directory"
    );
}

/// The digest script changes into the crate's directory ahead of its compiler, where the build
/// script starts its own `cc`, whatever directory its caller stands in. The digest script makes a
/// relative entry of `PATH` absolute against its caller's directory, so a caller that stands in
/// `native/` finds through it the compiler it would start itself, and not the one that the same
/// entry names from the crate's directory.
#[test]
fn the_header_digest_finds_its_compiler_through_a_relative_path_entry_of_its_caller() {
    let tree = Tree::new("header-digest-relative-path");
    let root = &tree.0;
    let (krate, include) = (root.join("crate"), root.join("include"));
    for dir in [&krate.join("native/bin"), &krate.join("bin"), &include] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(krate.join("native/bindings.h"), "").unwrap();
    for name in ["caller.h", "crate.h"] {
        std::fs::write(include.join(name), std::format!("int {};\n", &name[..1])).unwrap();
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/header-digest.sh");
    std::fs::copy(script, krate.join("native/header-digest.sh")).unwrap();
    let named = |header: &str| {
        std::format!(
            "{GCC}echo 'x: native/bindings.h {}/{header}'\n",
            include.display()
        )
    };
    executable(&krate.join("native/bin"), "cc", &named("caller.h"));
    executable(&krate.join("bin"), "cc", &named("crate.h"));
    let inherited = std::env::var_os("PATH").unwrap();
    let digest = |first: &Path| {
        let path = std::env::join_paths(
            std::iter::once(first.to_path_buf()).chain(std::env::split_paths(&inherited)),
        )
        .unwrap();
        let output = Command::new("bash")
            .arg("header-digest.sh")
            .arg(&include)
            .current_dir(krate.join("native"))
            .env_remove("CDPATH")
            .env_remove("BASH_ENV")
            .env("PATH", &path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}: {stderr}", first.display());
        String::from_utf8(output.stdout).unwrap()
    };
    let by_full_path = digest(&krate.join("native/bin"));
    assert!(one_digest(&by_full_path, 64), "{by_full_path:?}");
    assert_ne!(by_full_path, digest(&krate.join("bin")));
    assert_eq!(digest(Path::new("bin")), by_full_path);
}

/// The lines a stand-in `cc` opens with so that the digest script takes it for GCC: asked to
/// preprocess the three names of the script's test of its driver, it gives a number for the first
/// and leaves the two of Clang as they stand.
const GCC: &str =
    "case \" $* \" in *' -E '*) echo '11 __clang__ __clang_version__'; exit ;; esac\n";

/// Makes under `root` a scratch crate `crate` with the checkout's digest script and an empty
/// `native/bindings.h`, an include root `include` with the header `a.h`, and a directory `stub`
/// for stand-in programs. Returns the three.
fn listing_tree(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let (krate, stub, include) = (root.join("crate"), root.join("stub"), root.join("include"));
    for dir in [&krate.join("native"), &stub, &include] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(krate.join("native/bindings.h"), "").unwrap();
    std::fs::write(include.join("a.h"), "int a;\n").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/header-digest.sh");
    std::fs::copy(script, krate.join("native/header-digest.sh")).unwrap();
    (krate, stub, include)
}

/// The start of the digest script of `krate` over `words`, the include root and the flags, under
/// a `PATH` that `stub` leads and without the start-up file of the test's caller, whose text
/// would stand in the output the cases compare.
fn listing_command(krate: &Path, stub: &Path, words: &[&OsStr]) -> Command {
    let inherited = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(stub.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .unwrap();
    let mut command = Command::new("bash");
    command
        .arg("native/header-digest.sh")
        .args(words)
        .current_dir(krate)
        .env_remove("CDPATH")
        .env_remove("BASH_ENV")
        .env("PATH", path);
    command
}

/// The run of [`listing_command`].
fn listing_digest(krate: &Path, stub: &Path, words: &[&OsStr]) -> std::process::Output {
    listing_command(krate, stub, words).output().unwrap()
}

/// Under an inherited `nocasematch` a pattern of the shell matches without regard to case, and
/// the search directory `-Includes` of an install's flags would read as a file the flags force
/// in, which row L6 refuses where the listing holds no such file. The digest script turns the
/// option off at its start: under a start-up file that sets it, the flag gives the digest it
/// gives without the file, so the script reads each flag by its bytes.
#[test]
fn the_header_digest_reads_a_flag_by_its_bytes_under_an_inherited_nocasematch() {
    let tree = Tree::new("header-digest-nocasematch");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    let listing = std::format!(
        "{GCC}echo 'x: native/bindings.h {}/a.h'\n",
        include.display()
    );
    executable(&stub, "cc", &listing);
    let startup = root.join("startup.sh");
    std::fs::write(&startup, "shopt -s nocasematch\n").unwrap();
    let words = [include.as_os_str(), OsStr::new("-Includes")];
    let plain = listing_digest(&krate, &stub, &words);
    let stderr = String::from_utf8_lossy(&plain.stderr);
    assert!(plain.status.success(), "{stderr}");
    let digest = String::from_utf8(plain.stdout).unwrap();
    assert_eq!(digest, stream_digest(root, b"a.h\0int a;\n"));
    let blind = listing_command(&krate, &stub, &words)
        .env("BASH_ENV", &startup)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&blind.stderr);
    assert!(blind.status.success(), "{stderr}");
    assert_eq!(String::from_utf8(blind.stdout).unwrap(), digest);
}

/// The words behind each refusal of a listing: the row of the table in the digest script.
fn listing_row(name: &str) -> String {
    std::format!(
        " (row {name} of the table of the listing in crates/spdk-sys/native/header-digest.sh)\n"
    )
}

/// The SHA-256 of `stream`, the name records and bytes a digest covers, by `sha256sum`.
fn stream_digest(root: &Path, stream: &[u8]) -> String {
    std::fs::write(root.join("records"), stream).unwrap();
    let hashed = Command::new("sha256sum")
        .arg(root.join("records"))
        .output()
        .unwrap();
    let line = String::from_utf8(hashed.stdout).unwrap();
    std::format!("{}\n", line.split(' ').next().unwrap())
}

/// The listing is read as the one rule it is. A stand-in GCC prints the file `deps` beside it. A
/// rule of two lines gives the digest of its two headers. Every listing outside the table's form
/// is refused by its row, with no digest, where a reader of every word of every line hashes a
/// file in a header's place: a name that a line feed cuts, whose first part names a file under
/// the include root and whose rest stands on a line of its own; a blank line and a second rule
/// behind the rule's end; the phony target that `-MP` writes for a header, at whose name with
/// the colon a file stands; a first line of two targets; a rule whose last line ends in a
/// continuation; and a listing of no line, which holds no rule and is refused by row L3, also
/// where the flags force a file in, which row L6 would look for among no names.
#[test]
fn the_header_digest_reads_the_listing_as_one_rule_and_refuses_each_line_outside_it() {
    let tree = Tree::new("header-digest-rule");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    std::fs::create_dir(include.join("sub")).unwrap();
    std::fs::write(include.join("sub/b.h"), "int b;\n").unwrap();
    for planted in ["cut", "a.h:"] {
        std::fs::write(include.join(planted), "int planted;\n").unwrap();
    }
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    let at = include.display();
    let digest = |deps: &str| {
        std::fs::write(stub.join("deps"), deps).unwrap();
        listing_digest(&krate, &stub, &[include.as_os_str()])
    };
    let rule = digest(&std::format!(
        "x: native/bindings.h {at}/a.h \\\n {at}/sub/b.h /usr/include/stdint.h\n"
    ));
    let stderr = String::from_utf8_lossy(&rule.stderr);
    assert!(rule.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(rule.stdout).unwrap(),
        stream_digest(root, b"a.h\0int a;\nsub/b.h\0int b;\n")
    );
    let behind = |line: &str| {
        std::format!("header-digest.sh: cc lists a line behind the end of its one rule: {line}")
    };
    let rows = [
        (
            std::format!("x: native/bindings.h {at}/a.h \\\n {at}/cut\ntail/b.h\n"),
            behind("tail/b.h"),
            "L4",
        ),
        (
            std::format!("x: native/bindings.h {at}/a.h\n\n"),
            behind(""),
            "L4",
        ),
        (
            std::format!("x: native/bindings.h {at}/a.h\ny: {at}/sub/b.h\n"),
            behind(&std::format!("y: {at}/sub/b.h")),
            "L4",
        ),
        (
            std::format!("x: native/bindings.h {at}/a.h\n{at}/a.h:\n"),
            behind(&std::format!("{at}/a.h:")),
            "L4",
        ),
        (
            std::format!("y x: native/bindings.h {at}/a.h\n"),
            std::format!(
                "header-digest.sh: cc lists no rule of the one target x on its first line: y x: \
                 native/bindings.h {at}/a.h"
            ),
            "L3",
        ),
        (
            std::format!("x: native/bindings.h {at}/a.h \\\n"),
            "header-digest.sh: cc lists a rule whose last line ends in a continuation".to_string(),
            "L4",
        ),
        (
            String::new(),
            "header-digest.sh: cc lists no rule of the one target x on its first line: "
                .to_string(),
            "L3",
        ),
    ];
    for (deps, what, table) in rows {
        let refused = digest(&deps);
        assert_eq!(refused.status.code(), Some(1), "{deps:?}");
        assert!(refused.stdout.is_empty(), "{deps:?} gave a digest");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            std::format!("{what}{}", listing_row(table)),
            "{deps:?}"
        );
    }
    std::fs::write(stub.join("deps"), "").unwrap();
    let forced = [
        include.as_os_str(),
        OsStr::new("-include"),
        OsStr::new("a.h"),
    ];
    let empty = listing_digest(&krate, &stub, &forced);
    assert_eq!(empty.status.code(), Some(1));
    assert!(empty.stdout.is_empty(), "a listing of no line: a digest");
    assert_eq!(
        String::from_utf8_lossy(&empty.stderr),
        std::format!(
            "header-digest.sh: cc lists no rule of the one target x on its first line: {}",
            listing_row("L3")
        )
    );
}

/// A listing holds at most 1,048,576 bytes, and the read ends one byte past that bound. A
/// stand-in GCC prints the file `deps` beside it and then, where the file `more` stands, that
/// file, and leaves a mark behind a whole write of it. A rule of the bound's bytes, padded with
/// spaces, gives the digest of its one header; the same rule with one space more is refused by
/// the bound and its row with no digest, also where 4 MiB follow it, and the mark of a whole
/// write is absent.
#[test]
fn the_header_digest_refuses_a_listing_above_its_bound_and_reads_no_further() {
    const BOUND: usize = 1 << 20;
    let tree = Tree::new("header-digest-bound");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    let printing = std::format!(
        "{GCC}cat \"${{0%/*}}/deps\"\n[ ! -e \"${{0%/*}}/more\" ] || {{ cat \"${{0%/*}}/more\" && : > \
         \"${{0%/*}}/whole\"; }}\n"
    );
    executable(&stub, "cc", &printing);
    let rule = |bytes: usize| {
        let (head, tail) = (
            "x: native/bindings.h",
            std::format!(" {}/a.h\n", include.display()),
        );
        let spaces = " ".repeat(bytes - head.len() - tail.len());
        std::fs::write(stub.join("deps"), std::format!("{head}{spaces}{tail}")).unwrap();
        listing_digest(&krate, &stub, &[include.as_os_str()])
    };
    let within = rule(BOUND);
    let stderr = String::from_utf8_lossy(&within.stderr);
    assert!(within.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(within.stdout).unwrap(),
        stream_digest(root, b"a.h\0int a;\n")
    );
    let above = std::format!(
        "header-digest.sh: cc lists more than 1048576 bytes{}",
        listing_row("L2")
    );
    for more in [false, true] {
        if more {
            std::fs::write(stub.join("more"), std::vec![b' '; 4 << 20]).unwrap();
        }
        let refused = rule(BOUND + 1);
        assert_eq!(refused.status.code(), Some(1), "more: {more}");
        assert!(refused.stdout.is_empty(), "more: {more}: a digest");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            above,
            "more: {more}"
        );
    }
    assert!(
        !stub.join("whole").exists(),
        "the script read 4 MiB behind the byte above the bound"
    );
}

/// The reader of the listing is `head`, and a reader that fails has handed on a part of the
/// listing. A stand-in GCC lists two headers on one line, and with the host's `head` the script
/// gives the digest of the two. A stand-in `head` then takes the whole listing, so that the
/// compiler ends at status 0, hands on the part that ends behind the first header's name and
/// exits 1. That part reads as a whole rule of one header, and a script that kept the compiler's
/// status alone printed the digest of that header: the script ends at status 1, with its line on
/// the readers' statuses and no digest. A compiler that exits 3 behind its whole listing, under
/// the host's `head`, ends the script at its own status, 3, with no digest. A stand-in `tr`,
/// under the host's `head`, then passes the driver's answer through, takes the whole listing,
/// hands on the same part and exits 7: the script ends at status 1 with the readers' statuses
/// 0 and 7 and no digest, where a script that kept the status of `head` alone printed the
/// digest of the one header.
#[test]
fn the_header_digest_ends_where_the_reader_of_its_listing_failed_behind_a_part_of_it() {
    let tree = Tree::new("header-digest-reader");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    std::fs::write(include.join("b.h"), "int b;\n").unwrap();
    let at = include.display();
    let part = std::format!("x: native/bindings.h {at}/a.h");
    std::fs::write(stub.join("deps"), std::format!("{part} {at}/b.h\n")).unwrap();
    std::fs::write(stub.join("part"), &part).unwrap();
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    let whole = listing_digest(&krate, &stub, &[include.as_os_str()]);
    let stderr = String::from_utf8_lossy(&whole.stderr);
    assert!(whole.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(whole.stdout).unwrap(),
        stream_digest(root, b"a.h\0int a;\nb.h\0int b;\n")
    );
    let failing = std::format!("{GCC}cat \"${{0%/*}}/deps\"\nexit 3\n");
    executable(&stub, "cc", &failing);
    let failed = listing_digest(&krate, &stub, &[include.as_os_str()]);
    assert_eq!(failed.status.code(), Some(3));
    assert!(failed.stdout.is_empty(), "a digest of a failed compiler");
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    let failing = "cat > /dev/null\ncat \"${0%/*}/part\"\nexit 1\n";
    executable(&stub, "head", failing);
    let cut = listing_digest(&krate, &stub, &[include.as_os_str()]);
    assert_eq!(cut.status.code(), Some(1));
    assert!(cut.stdout.is_empty(), "a digest of a part of the listing");
    assert_eq!(
        String::from_utf8_lossy(&cut.stderr),
        "header-digest.sh: the readers of cc's listing, head and tr, ended with status 1 and 0\n"
    );
    std::fs::remove_file(stub.join("head")).unwrap();
    let failing = "text=$(cat)\ncase $text in x:*) cat \"${0%/*}/part\"; exit 7 ;; esac\n\
                   printf '%s\\n' \"$text\"\n";
    executable(&stub, "tr", failing);
    let cut = listing_digest(&krate, &stub, &[include.as_os_str()]);
    assert_eq!(cut.status.code(), Some(1));
    assert!(cut.stdout.is_empty(), "a digest of a part of the listing");
    assert_eq!(
        String::from_utf8_lossy(&cut.stderr),
        "header-digest.sh: the readers of cc's listing, head and tr, ended with status 0 and 7\n"
    );
}

/// The shell drops a NUL byte from a text it keeps, so the script reads each NUL byte of the
/// listing and of the driver's answer as a dollar sign, which its table refuses. A stand-in GCC
/// lists a name with a NUL byte inside it whose spelling without the byte is the header `a.h`
/// under the include root: a script that kept the listing as the shell leaves it hashed that
/// header, and the script refuses the name by row L5, with a dollar sign in the byte's place.
/// A rule of the bound and one byte, one of them a NUL byte, is refused by row L2, where the
/// shell's count is the bound's. A driver whose answer to the three names holds a NUL byte is
/// refused by row L1. No row gives a digest.
#[test]
fn the_header_digest_reads_a_nul_byte_of_the_listing_as_a_dollar_sign_and_counts_it() {
    const BOUND: usize = 1 << 20;
    let tree = Tree::new("header-digest-nul");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    let at = include.display();
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    let refused = |deps: &[u8], line: &str| {
        std::fs::write(stub.join("deps"), deps).unwrap();
        let refused = listing_digest(&krate, &stub, &[include.as_os_str()]);
        assert_eq!(refused.status.code(), Some(1), "{line}");
        assert!(refused.stdout.is_empty(), "{line}: a digest");
        assert_eq!(String::from_utf8_lossy(&refused.stderr), line);
    };
    let named = std::format!(
        "header-digest.sh: cc lists a file whose name holds a space, a tab, a number sign, a \
         backslash or a dollar sign, which the digest does not read: {at}/a$.h{}",
        listing_row("L5")
    );
    refused(
        std::format!("x: native/bindings.h {at}/a\0.h\n").as_bytes(),
        &named,
    );
    let (head, tail) = ("x: native/bindings.h", std::format!(" {at}/a.h\n"));
    let spaces = " ".repeat(BOUND - head.len() - tail.len());
    let above = std::format!(
        "header-digest.sh: cc lists more than 1048576 bytes{}",
        listing_row("L2")
    );
    refused(std::format!("{head}{spaces}\0{tail}").as_bytes(), &above);
    let answer = "case \" $* \" in *' -E '*) printf '11 __clang__\\0 __clang_version__\\n'; exit ;; \
                  esac\ncat \"${0%/*}/deps\"\n";
    executable(&stub, "cc", answer);
    let driver = std::format!(
        "header-digest.sh: cc is not GCC, whose listing alone the digest reads: it preprocesses \
         `__GNUC__ __clang__ __clang_version__` to `11 __clang__$ __clang_version__`{}",
        listing_row("L1")
    );
    refused(
        std::format!("x: native/bindings.h {at}/a.h\n").as_bytes(),
        &driver,
    );
}

/// The digest script reads the listing in GCC's form and checks its driver first: it gives `cc`
/// three names to preprocess and reads a listing only where the answer is GCC's, a number for
/// `__GNUC__` with `__clang__` and `__clang_version__` as they stand. A stand-in that answers as
/// Clang does, with its
/// version for the third name, and one that fails are refused by what they answered and row L1,
/// with no digest, and neither is asked for a listing: the stand-in leaves a mark where it is.
#[test]
fn the_header_digest_refuses_a_driver_other_than_gcc_by_what_it_preprocesses() {
    let tree = Tree::new("header-digest-driver");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    let listed = stub.join("listed");
    for (probe, answered) in [
        (
            "echo '4 1 \"15.0.7 (AWS 15.0.7-3.amzn2023.0.4)\"'; exit",
            "4 1 \"15.0.7 (AWS 15.0.7-3.amzn2023.0.4)\"",
        ),
        ("exit 1", ""),
    ] {
        let driver = std::format!(
            "case \" $* \" in *' -E '*) {probe} ;; esac\n: > \"${{0%/*}}/listed\"\necho 'x: \
             native/bindings.h {}/a.h'\n",
            include.display()
        );
        executable(&stub, "cc", &driver);
        let refused = listing_digest(&krate, &stub, &[include.as_os_str()]);
        assert_eq!(refused.status.code(), Some(1), "{probe}");
        assert!(refused.stdout.is_empty(), "{probe}: a digest");
        let what = std::format!(
            "header-digest.sh: cc is not GCC, whose listing alone the digest reads: it \
             preprocesses `__GNUC__ __clang__ __clang_version__` to `{answered}`{}",
            listing_row("L1")
        );
        assert_eq!(String::from_utf8_lossy(&refused.stderr), what, "{probe}");
        assert!(!listed.exists(), "{probe}: the script asked for a listing");
    }
}

/// The digest's compiler starts as the shim's compile starts: in the crate directory, with
/// `-Inative` ahead of the install's flags and the source by its path `native/bindings.h`. A
/// stand-in GCC writes its working directory and its words beside it. Under the host's `cc`, a
/// file the flags force in is looked up in the compiler's working directory first, and behind
/// `-Inative` ahead of the include root: a `forced.h` in the crate directory or in `native/` is
/// then the file the shim compiles against, and stands outside the digest. The script refuses
/// each by the name the compiler lists it under and row L6, where the install's own gives the
/// digest of its two headers. The flag's joined spelling, `-includeforced.h`, reads as its two
/// words do, and of two forced includes the second is held to the include root as the first is.
/// A stand-in GCC whose listing names no file for the forced include is refused by the row as
/// well, under either spelling. An include root that opens with no slash names one directory to
/// the compiler and another to the script's caller, and is refused ahead of the compiler.
#[test]
fn the_header_digest_compiles_where_the_shim_compiles_and_refuses_a_forced_include_outside_the_include_root()
 {
    let tree = Tree::new("header-digest-shim-form");
    let root = &tree.0;
    let (krate, stub, _) = listing_tree(root);
    let include = krate.join("include");
    std::fs::create_dir(&include).unwrap();
    std::fs::write(krate.join("native/bindings.h"), "#include <own.h>\n").unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    std::fs::write(include.join("forced.h"), "#define FORCED 1\n").unwrap();
    let flag = std::format!("-I{}", include.display());
    let words = [
        include.as_os_str(),
        OsStr::new(&flag),
        OsStr::new("-include"),
        OsStr::new("forced.h"),
    ];
    let noting = std::format!(
        "{GCC}pwd -P > \"${{0%/*}}/directory\"\nprintf '%s\\n' \"$@\" > \"${{0%/*}}/words\"\necho \
         'x: native/bindings.h {0}/forced.h {0}/own.h'\n",
        include.display()
    );
    executable(&stub, "cc", &noting);
    let noted = listing_digest(&krate, &stub, &words);
    let stderr = String::from_utf8_lossy(&noted.stderr);
    assert!(noted.status.success(), "{stderr}");
    let read = |name: &str| std::fs::read_to_string(stub.join(name)).unwrap();
    assert_eq!(read("directory"), std::format!("{}\n", krate.display()));
    assert_eq!(
        read("words"),
        std::format!("-Inative\n{flag}\n-include\nforced.h\n-M\n-MT\nx\nnative/bindings.h\n")
    );
    std::fs::remove_file(stub.join("cc")).unwrap();
    let own = listing_digest(&krate, &stub, &words);
    let stderr = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(own.stdout).unwrap(),
        stream_digest(root, b"forced.h\0#define FORCED 1\nown.h\0int own;\n")
    );
    for stray in ["forced.h", "native/forced.h"] {
        std::fs::write(krate.join(stray), "#define FORCED 2\n").unwrap();
        let refused = listing_digest(&krate, &stub, &words);
        assert_eq!(refused.status.code(), Some(1), "{stray}");
        assert!(refused.stdout.is_empty(), "{stray}: a digest");
        let what = std::format!(
            "header-digest.sh: cc lists the forced include forced.h as {stray}, outside the \
             include root{}",
            listing_row("L6")
        );
        assert_eq!(String::from_utf8_lossy(&refused.stderr), what, "{stray}");
        std::fs::remove_file(krate.join(stray)).unwrap();
    }
    let outside = |words: &[&OsStr], stray: &str| {
        std::fs::write(krate.join(stray), "#define FORCED 2\n").unwrap();
        let refused = listing_digest(&krate, &stub, words);
        assert_eq!(refused.status.code(), Some(1), "{stray}");
        assert!(refused.stdout.is_empty(), "{stray}: a digest");
        let what = std::format!(
            "header-digest.sh: cc lists the forced include {stray} as {stray}, outside the \
             include root{}",
            listing_row("L6")
        );
        assert_eq!(String::from_utf8_lossy(&refused.stderr), what, "{stray}");
        std::fs::remove_file(krate.join(stray)).unwrap();
    };
    let joined = [
        include.as_os_str(),
        OsStr::new(&flag),
        OsStr::new("-includeforced.h"),
    ];
    let own = listing_digest(&krate, &stub, &joined);
    let stderr = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(own.stdout).unwrap(),
        stream_digest(root, b"forced.h\0#define FORCED 1\nown.h\0int own;\n")
    );
    outside(&joined, "forced.h");
    let second = [
        words[0],
        words[1],
        words[2],
        words[3],
        OsStr::new("-include"),
        OsStr::new("second.h"),
    ];
    outside(&second, "second.h");
    let unlisted = std::format!(
        "{GCC}echo 'x: native/bindings.h {}/own.h'\n",
        include.display()
    );
    executable(&stub, "cc", &unlisted);
    let physical = std::fs::canonicalize(&include).unwrap();
    for words in [&words[..], &joined[..]] {
        let refused = listing_digest(&krate, &stub, words);
        assert_eq!(refused.status.code(), Some(1));
        assert!(
            refused.stdout.is_empty(),
            "an unlisted forced include: a digest"
        );
        let what = std::format!(
            "header-digest.sh: cc lists the forced include forced.h under neither {}/ nor {}/{}",
            include.display(),
            physical.display(),
            listing_row("L6")
        );
        assert_eq!(String::from_utf8_lossy(&refused.stderr), what);
    }
    let relative = [
        OsStr::new("include"),
        OsStr::new("-Iinclude"),
        OsStr::new("-include"),
        OsStr::new("forced.h"),
    ];
    let refused = listing_digest(&krate, &stub, &relative);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        refused.stdout.is_empty(),
        "a relative include root: a digest"
    );
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr),
        "header-digest.sh: the include root include opens with no slash; the compiler would \
         resolve it from the crate directory\n"
    );
}

/// Row L6 reads a forced include by the flag `-include` alone, so a flag that forces a file in
/// by another spelling is refused ahead of the compiler, by the flag and the row, with no
/// digest. Under the host's `cc` each of these spellings brings in the `forced.h` of the crate
/// directory, which the listing names as any other file outside the include root: a script that
/// read `-include` alone printed the digest of the install's one header for it. The word
/// `--include-directory=`, a search directory under a long name that opens as the forced
/// include's does, forces no file in and gives that digest. A stand-in `cc` leaves a mark where
/// it is started for a listing, with `-M`, and hands each start to the host's compiler: no mark
/// stands behind a refused spelling, so the refusal comes ahead of the listing, and one stands
/// behind the allowed word.
#[test]
fn the_header_digest_refuses_a_flag_that_forces_a_file_in_by_a_spelling_it_does_not_read() {
    let tree = Tree::new("header-digest-spellings");
    let root = &tree.0;
    let (krate, stub, _) = listing_tree(root);
    let include = krate.join("include");
    std::fs::create_dir(&include).unwrap();
    std::fs::write(krate.join("native/bindings.h"), "#include <own.h>\n").unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    std::fs::write(krate.join("forced.h"), "#define FORCED 2\n").unwrap();
    std::fs::write(krate.join("flags.rsp"), "-include forced.h\n").unwrap();
    let flag = std::format!("-I{}", include.display());
    let listed = stub.join("listed");
    executable(
        &stub,
        "cc",
        "case \" $* \" in *' -M '*) : > \"${0%/*}/listed\" ;; esac\n\
         PATH=${PATH#*:} exec cc \"$@\"\n",
    );
    let spellings: [&[&str]; 9] = [
        &["--include", "forced.h"],
        &["--include=forced.h"],
        &["-imacros", "forced.h"],
        &["-imacrosforced.h"],
        &["--imacros", "forced.h"],
        &["--imacros=forced.h"],
        &["-Wp,-include,forced.h"],
        &["-Xpreprocessor", "-include", "-Xpreprocessor", "forced.h"],
        &["@flags.rsp"],
    ];
    for spelling in spellings {
        let mut words = std::vec![include.as_os_str(), OsStr::new(&flag)];
        words.extend(spelling.iter().map(OsStr::new));
        let refused = listing_digest(&krate, &stub, &words);
        assert_eq!(refused.status.code(), Some(1), "{spelling:?}");
        assert!(refused.stdout.is_empty(), "{spelling:?}: a digest");
        let what = std::format!(
            "header-digest.sh: the flag {} forces a file in by a spelling the digest does not \
             read{}",
            spelling[0],
            listing_row("L6")
        );
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            what,
            "{spelling:?}"
        );
        assert!(!listed.exists(), "{spelling:?}: the listing call ran");
    }
    let directory = std::format!("--include-directory={}", include.display());
    let searched = listing_digest(
        &krate,
        &stub,
        &[include.as_os_str(), OsStr::new(&directory)],
    );
    let stderr = String::from_utf8_lossy(&searched.stderr);
    assert!(searched.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(searched.stdout).unwrap(),
        stream_digest(root, b"own.h\0int own;\n")
    );
    assert!(
        listed.exists(),
        "the allowed search directory reached no listing call"
    );
}

/// Row L6 refuses a response file in every place among the flags, the one behind `-include`
/// too. The compiler puts a response file's words in the word's place ahead of its reading of
/// any flag: under the host's `cc`, `-include @config.args` over a `config.args` of the crate
/// directory that holds the name of a header under the include root, `-imacros` and a header
/// outside it forces both headers in, and the listing names the second as any other file
/// outside the include root. A script that took the word behind `-include` for a name ahead of
/// its test for `@` found a header `@config.args` under the include root for it and printed a
/// digest, which the second header stands outside of. The script refuses the word by the flag
/// and the row, with no digest.
#[test]
fn the_header_digest_refuses_a_response_file_behind_an_include_flag() {
    let tree = Tree::new("header-digest-response-file");
    let root = &tree.0;
    let (krate, stub, _) = listing_tree(root);
    let (include, extra) = (krate.join("include"), root.join("extra"));
    for dir in [&include, &extra] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::write(krate.join("native/bindings.h"), "#include <own.h>\n").unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    std::fs::write(include.join("@config.args"), "#define NAMED 1\n").unwrap();
    std::fs::write(extra.join("y.h"), "#define OUTSIDE 1\n").unwrap();
    let held = std::format!(
        "{}/@config.args -imacros {}/y.h\n",
        include.display(),
        extra.display()
    );
    std::fs::write(krate.join("config.args"), held).unwrap();
    let flag = std::format!("-I{}", include.display());
    let words = [
        include.as_os_str(),
        OsStr::new(&flag),
        OsStr::new("-include"),
        OsStr::new("@config.args"),
    ];
    let refused = listing_digest(&krate, &stub, &words);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        refused.stdout.is_empty(),
        "a response file behind -include: a digest"
    );
    let what = std::format!(
        "header-digest.sh: the flag @config.args forces a file in by a spelling the digest does \
         not read{}",
        listing_row("L6")
    );
    assert_eq!(String::from_utf8_lossy(&refused.stderr), what);
}

/// Row L6 refuses flags that end in `-include` with no name behind it. The script starts its
/// compiler with its own `-M` behind the flags, and the compiler takes that word as the forced
/// file's name: under the host's `cc`, over flags that hold a `-M` of their own, a second search
/// directory and `-include` as their last word, the header `-M` of that directory is forced in
/// and listed, outside the include root. A script that kept no name for the row from such flags
/// printed the digest of the install's one header for them, the same digest whatever that file
/// holds. The script refuses the flags by the row ahead of the compiler, with no digest.
#[test]
fn the_header_digest_refuses_flags_that_end_in_an_include_flag_with_no_name() {
    let tree = Tree::new("header-digest-last-include");
    let root = &tree.0;
    let (krate, stub, _) = listing_tree(root);
    let (include, extra) = (krate.join("include"), root.join("extra"));
    for dir in [&include, &extra] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::write(krate.join("native/bindings.h"), "#include <own.h>\n").unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    std::fs::write(extra.join("-M"), "#define FORCED 1\n").unwrap();
    let (flag, second) = (
        std::format!("-I{}", include.display()),
        std::format!("-I{}", extra.display()),
    );
    let words = [
        include.as_os_str(),
        OsStr::new(&flag),
        OsStr::new(&second),
        OsStr::new("-M"),
        OsStr::new("-include"),
    ];
    let refused = listing_digest(&krate, &stub, &words);
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty(), "a last -include: a digest");
    let what = std::format!(
        "header-digest.sh: the flags end in -include with no name behind it, and the compiler \
         would take this script's -M as the forced file{}",
        listing_row("L6")
    );
    assert_eq!(String::from_utf8_lossy(&refused.stderr), what);
}

/// Row L5 refuses a tab or a number sign that stands raw inside an absolute name. GCC writes a
/// backslash ahead of either, which the row refuses, so a listing that holds one raw is no
/// listing of GCC's: Make ends a name at a tab and opens a comment at a number sign, and such a
/// listing names other files to Make than to a reader that parts it at spaces. A stand-in GCC
/// lists a header `a.h#note` of the include root and a second header behind it, which Make
/// reads as `a.h` and a comment: a script that read the names between the spaces printed the
/// digest of the two files. The script refuses the listing by the name and the row, with no
/// digest, and a name that a raw tab cuts in the same way.
#[test]
fn the_header_digest_refuses_an_absolute_name_that_holds_a_raw_tab_or_number_sign() {
    let tree = Tree::new("header-digest-raw-byte");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    let at = include.display();
    std::fs::write(include.join("a.h#note"), "int note;\n").unwrap();
    std::fs::write(include.join("b.h"), "int b;\n").unwrap();
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    for name in [
        std::format!("{at}/a.h#note"),
        std::format!("{at}/a.h\t{at}/b.h"),
    ] {
        let deps = std::format!("x: native/bindings.h {name} {at}/b.h\n");
        std::fs::write(stub.join("deps"), deps).unwrap();
        let refused = listing_digest(&krate, &stub, &[include.as_os_str()]);
        assert_eq!(refused.status.code(), Some(1), "{name:?}");
        assert!(refused.stdout.is_empty(), "{name:?}: a digest");
        let what = std::format!(
            "header-digest.sh: cc lists a file whose name holds a space, a tab, a number sign, \
             a backslash or a dollar sign, which the digest does not read: {name}{}",
            listing_row("L5")
        );
        assert_eq!(String::from_utf8_lossy(&refused.stderr), what, "{name:?}");
    }
}

/// Row L7: a listed name that is no absolute path is `native/bindings.h` or `native/shim.h`.
/// The digest's compiler searches `native/` ahead of the install's flags, as the shim's does,
/// and the regeneration's passes search it behind them. Under the host's `cc` and an include
/// root that is no system directory, a `shared.h` under `native/` stands in for the install's
/// header of that name: a script that kept the names under the include root alone printed the
/// digest of the one header left, for bindings made from the install's `shared.h`. The script
/// refuses the listing by the name and the row, and gives the digest of the install's two
/// headers once the file under `native/` is gone. A stand-in GCC then lists, each beside one
/// header under the include root: a header of the include root by a relative name, as a
/// relative search directory gives it, and a name that a tab or a number sign leads, each
/// refused by the row where it was left out of the digest; and `native/shim.h`, which gives the
/// digest.
#[test]
fn the_header_digest_refuses_a_listed_file_of_the_crate_other_than_its_two_headers() {
    let tree = Tree::new("header-digest-crate-file");
    let root = &tree.0;
    let (krate, stub, _) = listing_tree(root);
    let include = krate.join("include");
    std::fs::create_dir(&include).unwrap();
    let bindings = "#include <shared.h>\n#include <own.h>\n";
    std::fs::write(krate.join("native/bindings.h"), bindings).unwrap();
    std::fs::write(include.join("own.h"), "int own;\n").unwrap();
    std::fs::write(include.join("shared.h"), "int install;\n").unwrap();
    std::fs::write(krate.join("native/shared.h"), "int crate;\n").unwrap();
    let flag = std::format!("-I{}", include.display());
    let words = [include.as_os_str(), OsStr::new(&flag)];
    let refusal = |name: &str| {
        std::format!(
            "header-digest.sh: cc lists {name}, which is no absolute path and neither \
             native/bindings.h nor native/shim.h{}",
            listing_row("L7")
        )
    };
    let shadowed = listing_digest(&krate, &stub, &words);
    assert_eq!(shadowed.status.code(), Some(1));
    assert!(shadowed.stdout.is_empty(), "a header of native/: a digest");
    assert_eq!(
        String::from_utf8_lossy(&shadowed.stderr),
        refusal("native/shared.h")
    );
    std::fs::remove_file(krate.join("native/shared.h")).unwrap();
    let both = stream_digest(root, b"own.h\0int own;\nshared.h\0int install;\n");
    let own = listing_digest(&krate, &stub, &words);
    let stderr = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success(), "{stderr}");
    assert_eq!(String::from_utf8(own.stdout).unwrap(), both);
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    let at = include.display();
    let digest = |deps: &str| {
        std::fs::write(stub.join("deps"), deps).unwrap();
        listing_digest(&krate, &stub, &words)
    };
    for name in [
        "include/shared.h".to_string(),
        std::format!("\t{at}/shared.h"),
        std::format!("#{at}/shared.h"),
    ] {
        let refused = digest(&std::format!("x: native/bindings.h {at}/own.h {name}\n"));
        assert_eq!(refused.status.code(), Some(1), "{name:?}");
        assert!(refused.stdout.is_empty(), "{name:?}: a digest");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            refusal(&name),
            "{name:?}"
        );
    }
    let shim = digest(&std::format!(
        "x: native/bindings.h native/shim.h {at}/own.h {at}/shared.h\n"
    ));
    let stderr = String::from_utf8_lossy(&shim.stderr);
    assert!(shim.status.success(), "{stderr}");
    assert_eq!(String::from_utf8(shim.stdout).unwrap(), both);
}

/// Row L7 passes the crate's own two headers by their names, and the script refuses an include
/// root that holds an entry of either name. The digest's compiler searches `native/` ahead of
/// the install's flags and the regeneration's passes search it behind them: under the host's
/// `cc`, an install header that includes `<shim.h>` over an include root with a `shim.h` of its
/// own is listed with `native/shim.h`, the crate's file, where the regeneration reads the
/// include root's. A script that passed the name alone printed one digest for that install
/// whatever its `shim.h` holds. The script refuses the include root by the name and the row
/// ahead of the compiler, and one that holds a `bindings.h`, and gives the digest of the
/// install's one header once neither stands there.
#[test]
fn the_header_digest_refuses_an_include_root_that_holds_a_name_of_the_crate_s_two_headers() {
    let tree = Tree::new("header-digest-own-names");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    std::fs::write(krate.join("native/bindings.h"), "#include <a.h>\n").unwrap();
    std::fs::write(krate.join("native/shim.h"), "#define CRATE 1\n").unwrap();
    std::fs::write(include.join("a.h"), "#include <shim.h>\nint a;\n").unwrap();
    let flag = std::format!("-I{}", include.display());
    let words = [include.as_os_str(), OsStr::new(&flag)];
    for own in ["shim.h", "bindings.h"] {
        std::fs::write(include.join(own), "#define INSTALL 1\n").unwrap();
        let refused = listing_digest(&krate, &stub, &words);
        assert_eq!(refused.status.code(), Some(1), "{own}");
        assert!(refused.stdout.is_empty(), "{own}: a digest");
        let what = std::format!(
            "header-digest.sh: the include root {} holds {own}, the name of a header of the \
             crate, which an install header would read from native/ in this listing and from \
             the include root in the regeneration{}",
            include.display(),
            listing_row("L7")
        );
        assert_eq!(String::from_utf8_lossy(&refused.stderr), what, "{own}");
        std::fs::remove_file(include.join(own)).unwrap();
    }
    let own = listing_digest(&krate, &stub, &words);
    let stderr = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(own.stdout).unwrap(),
        stream_digest(root, b"a.h\0#include <shim.h>\nint a;\n")
    );
}

/// The header digest is the SHA-256 of one stream, each header's name, a NUL byte and the
/// header's bytes in byte order of the names, and the stream holds no length of a header. Two
/// sets of headers whose streams are equal so digest alike: two headers apart, and one header
/// whose bytes hold the name record and the bytes of the second behind its own. The texts that
/// say what the check of the digest holds an install to, in the crate, the build script, the
/// digest script and the hosts' guide, state the digest as that stream, and none says that an
/// install whose headers differ in a byte has another digest.
#[test]
fn the_header_digest_is_one_stream_of_names_and_bytes_and_the_texts_claim_no_more() {
    let tree = Tree::new("header-digest-stream");
    let root = &tree.0;
    let (krate, stub, include) = listing_tree(root);
    executable(&stub, "cc", &std::format!("{GCC}cat \"${{0%/*}}/deps\"\n"));
    let at = include.display();
    let digest = |deps: &str| {
        std::fs::write(stub.join("deps"), deps).unwrap();
        let run = listing_digest(&krate, &stub, &[include.as_os_str()]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{deps:?}: {stderr}");
        String::from_utf8(run.stdout).unwrap()
    };
    std::fs::write(include.join("b.h"), "int b;\n").unwrap();
    let apart = digest(&std::format!("x: native/bindings.h {at}/a.h {at}/b.h\n"));
    assert_eq!(apart, stream_digest(root, b"a.h\0int a;\nb.h\0int b;\n"));
    std::fs::write(include.join("a.h"), b"int a;\nb.h\0int b;\n").unwrap();
    let joined = digest(&std::format!("x: native/bindings.h {at}/a.h\n"));
    assert_eq!(joined, apart);
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in [
        "src/lib.rs",
        "build.rs",
        "native/header-digest.sh",
        "../../docs/agents/sim-hosts.md",
    ] {
        let text = std::fs::read_to_string(manifest.join(file)).unwrap();
        let marks: &[_] = &['/', '!', '#', ' '];
        let words: Vec<&str> = text
            .lines()
            .flat_map(|line| line.trim_start_matches(marks).split_whitespace())
            .collect();
        let prose = words.join(" ");
        let stream =
            "the SHA-256 of the stream of each header's name, a NUL byte and the header's bytes";
        assert!(prose.contains(stream), "{file} states no stream");
        assert!(
            !prose.contains("differ in a byte"),
            "{file} claims a refusal for a byte"
        );
    }
}

/// The metadata directories of the install the crate was built against, as the build read them.
pub(crate) fn install_metadata() -> OsString {
    std::env::var_os("SPDK_PKG_CONFIG_PATH").unwrap_or_else(|| "/usr/local/lib/pkgconfig".into())
}

/// What the compiled build script wrote to standard error where Cargo's start of it for a build of
/// the crate's own target, over the metadata directories `metadata`, ended at exit 1. `stub`, a
/// directory of stand-in programs, leads the script's `PATH`. The script gets no `OUT_DIR`: a run
/// that takes every answer of `pkg-config` ends where the script first asks for that directory,
/// and writes no file.
fn build_refusal(metadata: &OsStr, stub: Option<&Path>) -> String {
    build_refusal_under(metadata, stub, &[])
}

/// [`build_refusal`] of a script that Cargo started with each of `variables` in its environment.
fn build_refusal_under(
    metadata: &OsStr,
    stub: Option<&Path>,
    variables: &[(&str, &OsStr)],
) -> String {
    let inherited = std::env::var_os("PATH").unwrap();
    let led = stub.map(Path::to_path_buf).into_iter();
    let path = std::env::join_paths(led.chain(std::env::split_paths(&inherited))).unwrap();
    let target = env!("SPDK_SYS_PROBE_FLAGS").split('\x1f').next();
    let target = target
        .and_then(|flag| flag.strip_prefix("--target="))
        .unwrap();
    let run = Command::new(build_script())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
        .env("TARGET", target)
        .env("HOST", target)
        .env("SPDK_PKG_CONFIG_PATH", metadata)
        .env("PATH", path)
        .envs(variables.iter().copied())
        .env_remove("OUT_DIR")
        .env_remove("SPDK_SYS_BINDINGS_ONLY")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    stderr
}

/// A directory of `tree` whose `pkg-config` runs the shell text `body` for the query `query`,
/// where `$real` names the program of that name that the `PATH` behind the stand-in's own entry
/// finds, as the shell finds a program, and `"$@"` the query, and hands every other query to
/// that program. The stand-in's directory is the first entry of the `PATH` it runs under, as
/// [`build_refusal`] puts it: the stand-in takes that one entry off before it looks.
fn answering(tree: &Tree, query: &str, body: &str) -> PathBuf {
    let stub = tree.0.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let text = std::format!(
        "PATH=${{PATH#*:}}\nreal=$(type -P pkg-config) || exit\nif [ \"$*\" = '{query}' ]; \
         then\n{body}\nfi\nexec \"$real\" \"$@\"\n"
    );
    executable(&stub, "pkg-config", &text);
    stub
}

/// The row of the table of an answer, in the reader, that a refusal names behind its
/// query and what the answer held.
fn row(name: &str) -> String {
    std::format!(
        "(row {name} of the table of an answer in crates/kestrike-tools/src/tools/native_install/reader.rs)"
    )
}

/// libdpdk's libraries that join `-lasan` to the word ahead of it by a no-break space are one
/// answer that a reader of spaces and a reader of every white space take apart in two ways: the
/// first reads an ordinary install, and the second names the sanitizer's library. The build
/// refuses that answer by its query and the byte, 0xC2, the first of the no-break space's two,
/// ahead of the selection of the sanitizer and of the link plan.
#[test]
fn libdpdk_s_libraries_that_join_the_sanitizer_s_library_by_a_no_break_space_are_refused_by_their_query()
 {
    let tree = Tree::new("answer-no-break-space");
    let joined = r#"printf '%s\302\240-lasan\n' "$("$real" "$@")"; exit"#;
    let stub = answering(&tree, "--static --libs libdpdk", joined);
    let refusal = build_refusal(&install_metadata(), Some(&stub));
    let named = "pkg-config --static --libs libdpdk answered the byte 0xc2 at offset ";
    assert!(
        refusal.contains(named) && refusal.contains(&row("A4")),
        "{refusal}"
    );
}

/// A module's search paths that hold one directory whose name ends in an escaped space and `-L`
/// with libdpdk's library directory give a reader of white space a word equal to that directory,
/// under which a module that links from elsewhere passes the module link check. The build
/// refuses the answer by its query and the backslash, which stands at offset 12, behind
/// `-L/elsewhere`.
#[test]
fn a_module_s_search_paths_with_an_escaped_space_are_refused_by_their_query() {
    let tree = Tree::new("answer-escaped-directory");
    let escaped = r#"printf -- '-L/elsewhere\\ %s\n' "$("$real" "$@")"; exit"#;
    let stub = answering(&tree, "--libs-only-L spdk_nvme", escaped);
    let refusal = build_refusal(&install_metadata(), Some(&stub));
    let named = "pkg-config --libs-only-L spdk_nvme answered the byte 0x5c at offset 12, ";
    assert!(
        refusal.contains(named) && refusal.contains(&row("A4")),
        "{refusal}"
    );
}

/// Makes `prefix` with `lib/pkgconfig` in it and writes there the metadata of a stand-in install at
/// that prefix: for each module the build asks `pkg-config` for, a package file of the prefix and
/// its two directories, the three lines without which `pkg-config` reads no package, the flags
/// and the libraries. Returns the metadata directory.
fn stand_in_metadata(prefix: &Path) -> PathBuf {
    stand_in_package(prefix, "${prefix}/lib", "${prefix}/include")
}

/// [`stand_in_metadata`] whose package files state the library directory as `libdir` and the
/// include root as `includedir`, each as the file's text: a value may name the file's `prefix`
/// variable or be a path of its own.
fn stand_in_package(prefix: &Path, libdir: &str, includedir: &str) -> PathBuf {
    let directory = prefix.join("lib/pkgconfig");
    std::fs::create_dir_all(&directory).unwrap();
    for name in ["libdpdk", "spdk_nvme", "spdk_env_dpdk", "spdk_syslibs"] {
        let text = std::format!(
            "prefix={}\nlibdir={libdir}\nincludedir={includedir}\nName: {name}\n\
             Description: {name}\nVersion: 25.03.0\nCflags: -I${{includedir}} -mcpu=stub\n\
             Libs: -L${{libdir}}\n",
            prefix.display()
        );
        std::fs::write(directory.join(std::format!("{name}.pc")), text).unwrap();
    }
    directory
}

/// A package file may state libdpdk's library directory or its include root as a relative path,
/// and `pkg-config` prints it as the file holds it, with the matching `-L` word in each module's
/// search paths and the matching `-I` word as the first flag: the module link check and the
/// include root rule pass such an install, and the build, the lane and the digest script would
/// each resolve the path from a working directory of its own. The build refuses the install by
/// the query of the relative directory, its word and the row, ahead of every check that reads
/// the path. The same stand-in with both directories under its absolute prefix passes the reader
/// and ends at the selection of an install record, which names its flags.
#[test]
fn an_install_whose_library_directory_or_include_root_is_relative_is_refused_by_its_query() {
    let tree = Tree::new("answer-relative-directory");
    for (query, libdir, includedir, word) in [
        ("libdir", "lib", "${prefix}/include", "lib"),
        ("includedir", "${prefix}/lib", "include", "include"),
    ] {
        let metadata = stand_in_package(&tree.0.join(query), libdir, includedir);
        let refusal = build_refusal(metadata.as_os_str(), None);
        let named = std::format!(
            "pkg-config --variable={query} libdpdk answered the word `{word}`, which opens with \
             no slash where the query has a directory "
        );
        assert!(
            refusal.contains(&named) && refusal.contains(&row("A7")),
            "{query}: {refusal}"
        );
    }
    let prefix = tree.0.join("absolute");
    let refusal = build_refusal(stand_in_metadata(&prefix).as_os_str(), None);
    let selected = std::format!(
        ". Flags: -I{}/include -mcpu=stub -Inative` (recorded for ",
        prefix.display()
    );
    assert!(
        !refusal.contains("(row A")
            && refusal.contains("no install record names `Target: ")
            && refusal.contains(&selected),
        "absolute: {refusal}"
    );
}

/// The build's refusal of an install that no record names gives each target its routes, each
/// with its condition, whatever host runs the script: for an x86-64 target of the records the
/// regeneration, in a private checkout and with `SPDK_PKG_CONFIG_PATH` naming this install's
/// metadata, and the portable build behind it with the condition under which its install
/// selects a record; for an AArch64 install the regeneration under the condition of the CPU
/// guard, which reads the machine that the install's header defines and not the `-mcpu` word,
/// here the stand-in's; and for a target that no script writes a record of, a musl one, the
/// two targets of the records. The second stand-in's flags name no core, which
/// `regenerate.sh` refuses: its x86-64 refusal names the portable build and no regeneration,
/// and its AArch64 one no route. The refusal is one line of the script's error stream. A text
/// that ended each at the regeneration sends the musl target and the install of no core to a
/// script that writes no record of them.
#[test]
fn the_build_sends_an_install_no_record_names_to_the_portable_build_on_x86_64_alone() {
    let tree = Tree::new("unrecorded-routes");
    let metadata = stand_in_metadata(&tree.0.join("install"));
    let regeneration = "in a private checkout on a host that crates/spdk-sys/regenerate.sh \
                        serves, run that script with SPDK_PKG_CONFIG_PATH naming this install's \
                        metadata, as this build read it (the script reads \
                        /usr/local/lib/pkgconfig where that variable is unset): it writes this \
                        install's record into that checkout";
    let portable = "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2, \
                    where PREFIX is another absolute path, absent or an empty directory, builds \
                    the portable install, which selects a shipped \
                    record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to \
                    PREFIX/lib/pkgconfig";
    let guarded = std::format!(
        "); where this install's rte_build_config.h defines RTE_MACHINE as neoverse-n1, \
         neoverse-v1 or neoverse-v2, the machines that the crate's CPU guard, \
         crates/spdk-sys/native/cpu.c, holds a rule for, {regeneration}; the build compiles \
         that guard against this install's headers, and the guard admits no other machine"
    );
    let musl = "x86_64-unknown-linux-musl";
    let unserved = "); the install records name the targets aarch64-unknown-linux-gnu and \
                    x86_64-unknown-linux-gnu alone, and crates/spdk-sys/regenerate.sh writes a \
                    record of the GNU target that its host's machine names, so no regeneration \
                    writes a record of x86_64-unknown-linux-musl: build the crate for one of \
                    those two targets";
    let coreless = "); this install's flags name no -mcpu or -march core, and \
                    crates/spdk-sys/regenerate.sh refuses an install whose flags name none";
    let refused = |target: &str, routes: &str| {
        let variables = [("TARGET", OsStr::new(target)), ("HOST", OsStr::new(target))];
        let refusal = build_refusal_under(metadata.as_os_str(), None, &variables);
        let named = std::format!("no install record names `Target: {target}. Flags: ");
        let lines: Vec<&str> = refusal
            .lines()
            .filter(|line| line.contains(&named))
            .collect();
        assert!(
            matches!(lines.as_slice(), [line] if line.ends_with(routes)),
            "{target}: {refusal}"
        );
    };
    refused(ARM, &guarded);
    refused(X86, &std::format!("); {regeneration}; or {portable}"));
    refused(musl, unserved);
    for entry in std::fs::read_dir(&metadata).unwrap() {
        let file = entry.unwrap().path();
        let text = std::fs::read_to_string(&file).unwrap();
        let bare = text.replace(" -mcpu=stub\n", " -include rte_config.h\n");
        assert_ne!(bare, text, "{}", file.display());
        std::fs::write(&file, bare).unwrap();
    }
    refused(X86, &std::format!("{coreless}; {portable}"));
    refused(
        ARM,
        &std::format!("{coreless}, so no route goes on for this install"),
    );
}

/// pkgconf leaves a flag out of an answer where the flag names a directory of `CPATH` or of
/// `C_INCLUDE_PATH`, and a search path where it names one of `LIBRARY_PATH`. Under such a
/// variable that names the install's own include root or library directory, a `pkg-config` that
/// inherits the build's environment answers flags without the include root, which the include
/// root rule refuses, or module search paths without the library directory, which the module
/// link check refuses, and Cargo reruns the build for none of the three. The reader starts
/// `pkg-config` without them: under each, the build of a stand-in install takes the answers it
/// takes with none set and ends at the selection of an install record, which names the flags
/// with their include root.
#[test]
fn a_search_path_variable_of_the_build_s_caller_changes_no_answer_of_the_install_s_metadata() {
    let tree = Tree::new("answer-environment");
    let prefix = tree.0.join("install");
    let metadata = stand_in_metadata(&prefix);
    let (include, lib) = (prefix.join("include"), prefix.join("lib"));
    let selected = std::format!(
        ". Flags: -I{} -mcpu=stub -Inative` (recorded for ",
        include.display()
    );
    for (name, value) in [
        ("CPATH", &include),
        ("C_INCLUDE_PATH", &include),
        ("LIBRARY_PATH", &lib),
    ] {
        let variables = [(name, value.as_os_str())];
        let refusal = build_refusal_under(metadata.as_os_str(), None, &variables);
        assert!(
            refusal.contains("no install record names `Target: ") && refusal.contains(&selected),
            "{name}: {refusal}"
        );
    }
}

/// `pkg-config` prints a variable's value as the metadata file holds it and writes a backslash
/// ahead of each byte at or above 0x80 in a flags answer, so the flags of an install under a path
/// that is valid UTF-8 and not plain ASCII are bytes that are no UTF-8. The build refuses such an
/// install at its first query, the library directory, by the query, the byte and the row: 0xC3
/// opens the `e` with an acute accent at its offset in the prefix.
#[test]
fn an_install_under_a_path_that_is_not_plain_ascii_is_refused_by_its_first_query_and_the_row() {
    let tree = Tree::new("answer-not-ascii");
    let prefix = tree.0.join("caf\u{e9}");
    let refusal = build_refusal(stand_in_metadata(&prefix).as_os_str(), None);
    let at = prefix.to_str().unwrap().find('\u{e9}').unwrap();
    let named = std::format!(
        "pkg-config --variable=libdir libdpdk answered the byte 0xc3 at offset {at}, "
    );
    assert!(
        refusal.contains(&named) && refusal.contains(&row("A4")),
        "{refusal}"
    );
}

/// The build refuses a `SPDK_PKG_CONFIG_PATH` whose value is no UTF-8 by the variable's name and
/// starts no query: read as an unset variable, the value would turn the build's queries to the
/// default metadata directory. A stand-in `pkg-config` that leads the build's `PATH` leaves a
/// mark beside itself at each start and exits 1: behind the refusal no mark stands, and over a
/// metadata path of UTF-8 the same stand-in is started, so the absent mark is no stand-in that
/// the build could not reach.
#[test]
fn a_metadata_path_variable_that_is_no_utf8_is_refused_by_its_name_ahead_of_any_query() {
    use std::os::unix::ffi::OsStrExt;
    let tree = Tree::new("answer-path-no-utf8");
    let stub = tree.0.join("stub");
    std::fs::create_dir(&stub).unwrap();
    executable(&stub, "pkg-config", ": > \"${0%/*}/started\"\nexit 1\n");
    let started = stub.join("started");
    let no_utf8 = OsStr::from_bytes(b"/opt/spdk\xff/lib/pkgconfig");
    let refusal = build_refusal(no_utf8, Some(&stub));
    assert!(
        refusal.contains("SPDK_PKG_CONFIG_PATH holds a value that is no UTF-8")
            && !refusal.contains("pkg-config --"),
        "{refusal}"
    );
    assert!(
        !started.exists(),
        "the build started pkg-config for a metadata path that is no UTF-8"
    );
    let refusal = build_refusal(OsStr::new("/opt/spdk/lib/pkgconfig"), Some(&stub));
    let first = "pkg-config --variable=libdir libdpdk ended with status 1 ";
    assert!(refusal.contains(first) && started.exists(), "{refusal}");
}

/// Rows of the table of an answer through the build, with the prefixes that `pkg-config` escapes.
/// Over the crate's own install, a stand-in answers
/// the flags query alone: a space that a flag holds behind a backslash and a NUL byte are each
/// refused by the query, the byte and its offset; an answer of the bound's 65,536 bytes passes
/// the reader, so the build refuses its one long word by the include root rule, and an answer of
/// one byte more is refused by the bound. The read ends one byte past the bound: a stand-in that
/// writes 4 MiB behind such an answer ends at a write to the closed pipe and leaves no mark of a
/// whole write. Over a stand-in install at a prefix that holds one of `[`, `&`, `%`, `;`, `{`,
/// `!`, `*` and `?`, the real `pkg-config` prints the character bare in each variable's answer,
/// which the reader takes, and behind a backslash in the flags, which the reader refuses at that
/// backslash, two bytes for `-I` behind the character's own offset in the prefix. For a prefix
/// that holds `'`, `pkg-config` prints its variables and one empty line for each flags and
/// libraries query: the reader takes each answer, the flags hold no word, and the module link
/// check refuses the install. A metadata directory whose name holds a colon ahead of an absolute
/// path is two absolute entries of the metadata path, of which neither holds the package, and
/// the first query is refused by its exit status.
#[test]
fn the_table_of_an_answer_refuses_an_escaped_space_a_nul_byte_an_answer_above_its_bound_and_each_escaped_prefix()
 {
    const QUERY: &str = "--cflags libdpdk spdk_nvme spdk_env_dpdk";
    let tree = Tree::new("answer-table");
    assert!(
        in_list(&tree.0),
        "the case's tree {} holds a byte that pkg-config may escape ahead of the row's",
        tree.0.display()
    );
    let [answer, more, whole] = ["answer", "more", "whole"].map(|name| tree.0.join(name));
    let body = std::format!(
        "cat '{0}'\n[ ! -e '{1}' ] || {{ cat '{1}' && : > '{2}'; }}\nexit",
        answer.display(),
        more.display(),
        whole.display()
    );
    let stub = answering(&tree, QUERY, &body);
    let answered = |bytes: &[u8]| {
        std::fs::write(&answer, bytes).unwrap();
        build_refusal(&install_metadata(), Some(&stub))
    };
    let flags = |what: &str| std::format!("pkg-config {QUERY} answered {what}");
    for (bytes, byte, at) in [
        (&b"-I/opt/x/include -DNOTE=a\\ b \n"[..], "0x5c", 25),
        (b"-I/opt/x/include\0 -mcpu=stub \n", "0x00", 16),
    ] {
        let refusal = answered(bytes);
        let named = flags(&std::format!("the byte {byte} at offset {at}, "));
        assert!(
            refusal.contains(&named) && refusal.contains(&row("A4")),
            "{byte}: {refusal}"
        );
    }
    let mut long = std::vec![b'a'; 65_535];
    long.push(b'\n');
    let refusal = answered(&long);
    assert!(
        !refusal.contains("(row A") && refusal.contains(" name its include root "),
        "an answer of the bound's bytes: {}",
        &refusal[..refusal.len().min(400)]
    );
    long.insert(0, b'a');
    std::fs::write(&more, std::vec![b'a'; 4 << 20]).unwrap();
    let refusal = answered(&long);
    let named = flags("more than 65536 bytes ");
    assert!(
        refusal.contains(&named) && refusal.contains(&row("A2")),
        "an answer of a byte above the bound: {}",
        &refusal[..refusal.len().min(400)]
    );
    assert!(
        !whole.exists(),
        "the build read 4 MiB behind the byte above the bound"
    );
    for character in ['[', '&', '%', ';', '{', '!', '*', '?'] {
        let prefix = tree.0.join(std::format!("a{character}b"));
        let refusal = build_refusal(stand_in_metadata(&prefix).as_os_str(), None);
        let at = prefix.to_str().unwrap().find(character).unwrap() + 2;
        let named = flags(&std::format!("the byte 0x5c at offset {at}, "));
        assert!(
            refusal.contains(&named) && refusal.contains(&row("A4")),
            "{character}: {refusal}"
        );
    }
    let prefix = tree.0.join("a'b");
    let refusal = build_refusal(stand_in_metadata(&prefix).as_os_str(), None);
    let unlinked = std::format!(
        "spdk_nvme does not link from libdpdk's libdir {}/lib\n",
        prefix.display()
    );
    assert!(
        !refusal.contains("(row A") && refusal.contains(&unlinked),
        "': {refusal}"
    );
    let metadata = stand_in_metadata(&tree.0.join("a:/kestrike-absent"));
    let refusal = build_refusal(metadata.as_os_str(), None);
    let named = "pkg-config --variable=libdir libdpdk ended with status 1 ";
    assert!(
        refusal.contains(named) && refusal.contains(&row("A1")),
        "a colon: {refusal}"
    );
}

/// What the word `target-line` of the tool `native-install` gives for the install record
/// `record`, started through the checkout's launcher as `native/install.sh record` and the lane
/// script start it: its exit status and what it printed.
fn target_line(record: &Path) -> (Option<i32>, String) {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let output = Command::new("bash")
        .arg(launcher)
        .args(["native-install", "target-line"])
        .arg(record)
        .env_remove("BASH_ENV")
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

/// The form of a record's target line has two holders: `spaced` for the build, which reads a
/// record only where its target line is words of the answers' word bytes parted by single
/// spaces, and the word `target-line` of the tool `native-install`, from which
/// `native/install.sh record` and the lane script take a record's line. Each row gives one
/// record to both. A line of single spaces is read by the build and printed by the word, also
/// where a carriage return ends it ahead of its line feed. One with a tab, two spaces together,
/// a space at its end, a byte above ASCII, a backslash or a NUL byte is refused by the build as
/// invalid data, by a text that names the target line, and by the word at exit 1 with no line
/// printed: the install script's `normalize` parts a line at every blank, and a command
/// substitution drops a NUL byte, so a script that read such a line itself took it for the line
/// of single spaces.
#[test]
fn a_record_whose_target_line_holds_a_tab_is_refused_when_it_is_read() {
    let tree = Tree::new("record-target-line");
    let record = tree.0.join("installs/stub");
    std::fs::create_dir(record.parent().unwrap()).unwrap();
    let read = |flags: &str| {
        let text =
            std::format!("Target: x. Flags: {flags}\nHeader digest: 1\nOutput: 0123456789abcdef\n");
        std::fs::write(&record, text).unwrap();
        recorded(&tree.0)
    };
    for flags in ["-I/a/include -Inative", "-I/a/include -Inative\r"] {
        let plain = read(flags).unwrap();
        assert_eq!(
            plain
                .iter()
                .map(|install| &install.target)
                .collect::<Vec<_>>(),
            ["Target: x. Flags: -I/a/include -Inative"],
            "{flags:?}"
        );
        let printed = "Target: x. Flags: -I/a/include -Inative\n".to_string();
        assert_eq!(target_line(&record), (Some(0), printed), "{flags:?}");
    }
    for flags in [
        "-I/a/include\t-Inative",
        "-I/a/include  -Inative",
        "-I/a/include -Inative ",
        "-I/a/inclu\u{e9}de -Inative",
        "-I/a/include\\ -Inative",
        "-I/a/inc\0lude -Inative",
    ] {
        let refused = read(flags).expect_err(flags);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{flags:?}");
        let reason = refused.to_string();
        assert!(reason.contains("target line"), "{flags:?}: {reason}");
        assert_eq!(target_line(&record), (Some(1), String::new()), "{flags:?}");
    }
}
