//! What the build tells a builder whose install the install records turn down: the refusal of an
//! install that no record names, and of one whose headers digest otherwise than the record it
//! selects. Each text states what the build read, the flags line or the record and the digests,
//! and names each route on with the condition under which that route applies. It says nothing
//! of how a build that it has not read would end, and for an install that neither script serves
//! it says so and names no route. `native/install.sh record` names the same routes under the
//! same conditions where it refuses an install for the same cause. The module reads no install
//! and no record: the build script decides the refusal and hands in what it read, and a
//! condition on a file it does not hand in, as the machine an install's `rte_build_config.h`
//! defines, stands in the text as a condition.

use std::path::Path;
use std::string::String;

/// The one target whose portable install the records name. `install.sh` and `regenerate.sh`
/// write records of the GNU triples alone, so the portable build serves no other x86-64 target.
const PORTABLE_TARGET: &str = "x86_64-unknown-linux-gnu";

/// The targets of the shipped install records, the two supported ones. `install.sh` and
/// `regenerate.sh` each name a record by the machine they run on with the GNU suffix, so
/// neither writes a record of a target outside the GNU triples.
const RECORDED_TARGETS: [&str; 2] = ["aarch64-unknown-linux-gnu", PORTABLE_TARGET];

/// The condition under which the crate's CPU guard, `native/cpu.c`, admits an AArch64 install.
/// The build compiles the guard against the install's headers, and the guard asserts that
/// `RTE_MACHINE`, which `rte_build_config.h` defines, is one of three machines. The `-mcpu`
/// word of the install's flags does not decide it: DPDK's configuration writes
/// `-mcpu=neoverse-v1+crypto` for an install whose header defines the machine `neoverse-v1`.
/// The build script hands the module no header, so the text states the condition.
const GUARDED: &str = "this install's rte_build_config.h defines RTE_MACHINE as neoverse-n1, \
                       neoverse-v1 or neoverse-v2, the machines that the crate's CPU guard, \
                       crates/spdk-sys/native/cpu.c, holds a rule for";

/// The flag by which an install names the portable x86-64 core.
const PORTABLE_CORE: &str = "-march=x86-64-v2";

/// The regeneration that writes the record of the refused install. `regenerate.sh` reads the
/// install through `SPDK_PKG_CONFIG_PATH`, as the build does, and through
/// `/usr/local/lib/pkgconfig` where the variable is unset, so the text names the variable with
/// the refused install's metadata: a builder who set it for the build alone and ran the script
/// without it would write the record of the install under the default path. The script writes
/// into the checkout it runs in, so the text names a private one.
const REGENERATION: &str = "in a private checkout on a host that \
                            crates/spdk-sys/regenerate.sh serves, run that script with \
                            SPDK_PKG_CONFIG_PATH naming this install's metadata, as this build \
                            read it (the script reads /usr/local/lib/pkgconfig where that \
                            variable is unset): it writes this install's record into that \
                            checkout";

/// The lineage that `install.sh record` writes behind a regeneration, with its condition.
/// `record` compares the install's build record with the pins of the checkout it runs in and
/// measures the install against that record, whose lines hold the digests of the patch set and
/// of the build's inputs: it asks for those inputs, in whichever checkout holds them, and
/// refuses an install whose evidence is missing or differs, whoever made the install.
const LINEAGE: &str = "where that checkout holds the pins, the patch set and the build inputs \
                       that this install's build recorded in PREFIX/share/spdk-sys/build.txt, \
                       and the install measures as that file records, \
                       crates/spdk-sys/native/install.sh record with the install's prefix then \
                       writes its lineage into that record";

/// Whether one of the words of the target line `line` is `flag`.
fn names(line: &str, flag: &str) -> bool {
    line.split(' ').any(|word| word == flag)
}

/// Whether the flags of the target line `line` name a core: a word that opens with `-mcpu=`
/// or with `-march=`. `regenerate.sh` names a record by the first such word and refuses an
/// install whose flags hold none.
fn names_a_core(line: &str) -> bool {
    let core = |word: &str| word.starts_with("-mcpu=") || word.starts_with("-march=");
    line.split(' ').any(core)
}

/// Whether the target line `line` is one of [`PORTABLE_TARGET`].
fn of_the_portable_target(line: &str) -> bool {
    let target = line
        .strip_prefix("Target: ")
        .and_then(|rest| rest.split_once(". "));
    target.is_some_and(|(target, _)| target == PORTABLE_TARGET)
}

/// The option `install.sh build` takes for a sanitized install, or no text for an install of
/// no sanitizer. A sanitized install's target line holds ` Sanitizer: address. `.
fn sanitizer(line: &str) -> &'static str {
    match line.contains(" Sanitizer: address. ") {
        true => " --enable-asan",
        false => "",
    }
}

/// The build of the portable x86-64 install for an install of the target line `line`, with
/// the condition under which that install meets a shipped record. The
/// portable install's flags name `-march=x86-64-v2`, and `install.sh build` takes a prefix that
/// is absent or empty alone. The portable
/// build of a sanitized install takes `--enable-asan` as well: the portable sanitized install
/// selects a record of its own, and the build named without that option gives an install of no
/// sanitizer. DPDK's configuration can add a word to the flags, as `-mno-avx512f` where its
/// probe of the toolchain fails, so the text says when the built install selects a record and
/// does not say that it will.
fn portable(line: &str) -> String {
    std::format!(
        "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2{}, where PREFIX \
         is another absolute path, absent or an empty directory, builds the portable install, \
         which selects a shipped record where its flags are that record's; set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig",
        sanitizer(line)
    )
}

/// The build that gives an install of the kind the target line `line` records, as far as the
/// line shows it: `--target-arch=x86-64-v2` for a line of [`PORTABLE_TARGET`] whose flags name
/// that core, and `--enable-asan` for a sanitized one. A build named without them gives a
/// native install of no sanitizer, which selects another record than the refused install's.
/// The line holds no other option of the build that made the install, so the text asks for
/// each further one in words.
fn again(line: &str) -> String {
    let portable = of_the_portable_target(line) && names(line, PORTABLE_CORE);
    let core = if portable {
        " --target-arch=x86-64-v2"
    } else {
        ""
    };
    std::format!(
        "crates/spdk-sys/native/install.sh build PREFIX{core}{}, where PREFIX is another \
         absolute path, absent or an empty directory, with each further option the install's \
         own build took",
        sanitizer(line)
    )
}

/// The refusal of an install of `target` whose flags line `wanted` no record names. `lines` are
/// the target lines the checkout's records hold for `target`. The text states that no record
/// names the line and gives each route with its condition:
///
/// - A target outside [`RECORDED_TARGETS`], as a musl one, has no record and no script that
///   writes one, so the text names no regeneration and no build of an install.
/// - Flags that name no core, by [`names_a_core`], are flags `regenerate.sh` refuses, so the
///   text names no regeneration. For [`PORTABLE_TARGET`] it names the [`portable`] build, whose
///   flags name a core; for AArch64 it names no route.
/// - An AArch64 install is sent to [`REGENERATION`] under [`GUARDED`]: the guard reads the
///   machine the install's header defines, which the flags line does not show, so an install
///   of `-mcpu=neoverse-v1+crypto` is sent on where its header defines `neoverse-v1`.
/// - An install of [`PORTABLE_TARGET`] whose flags name [`PORTABLE_CORE`] is sent to
///   [`REGENERATION`] and to no portable build: it is a portable install already. The text
///   says that no record holds its flags line and says nothing of why.
/// - Every other install of [`PORTABLE_TARGET`] is sent to [`REGENERATION`] and to the
///   [`portable`] build.
pub fn unrecorded(wanted: &str, target: &str, lines: &[&String]) -> String {
    let coreless = "this install's flags name no -mcpu or -march core, and \
                    crates/spdk-sys/regenerate.sh refuses an install whose flags name none";
    let route = if !RECORDED_TARGETS.contains(&target) {
        std::format!(
            "the install records name the targets {} and {} alone, and \
             crates/spdk-sys/regenerate.sh writes a record of the GNU target that its host's \
             machine names, so no regeneration writes a record of {target}: build the crate \
             for one of those two targets",
            RECORDED_TARGETS[0],
            RECORDED_TARGETS[1]
        )
    } else if !names_a_core(wanted) && target == PORTABLE_TARGET {
        std::format!("{coreless}; {}", portable(wanted))
    } else if !names_a_core(wanted) {
        std::format!("{coreless}, so no route goes on for this install")
    } else if target != PORTABLE_TARGET {
        std::format!(
            "where {GUARDED}, {REGENERATION}; the build compiles that guard against this \
             install's headers, and the guard admits no other machine"
        )
    } else if names(wanted, PORTABLE_CORE) {
        std::format!(
            "this install's flags name the portable core, {PORTABLE_CORE}, and no record holds \
             this flags line; {REGENERATION}"
        )
    } else {
        std::format!("{REGENERATION}; or {}", portable(wanted))
    };
    std::format!("no install record names `{wanted}` (recorded for {target}: {lines:?}); {route}")
}

/// The refusal of an install whose headers digest `digest`, another value than `record` holds
/// for the target line `recorded`, which the install's flags selected. DPDK's configuration
/// writes what it finds on the build host into `rte_build_config.h`, a header the digest covers,
/// so the text sends the builder to that header and to the build's detections and names both
/// routes on: a build on a host with the development files of the record's host, named with the
/// options the record's line shows, and [`REGENERATION`], with [`LINEAGE`] behind it. For a
/// record of AArch64 both routes stand under [`GUARDED`]: an install of another machine, as a
/// generic one that selected a record a regeneration once wrote for it, meets the guard
/// whatever its record holds. A record whose flags name `-march=native` holds the headers that
/// one build host's compiler and configuration gave, so for an install of [`PORTABLE_TARGET`]
/// that selected such a record the text names the [`portable`] build as well: the digests
/// agree where the two builds wrote the same bytes, on whatever CPU each ran.
pub fn other_headers(digest: &str, record: &Path, recorded: &str) -> String {
    let x86 = of_the_portable_target(recorded);
    let native = if x86 && names(recorded, "-march=native") {
        std::format!(
            ". On x86-64 the headers of a -march=native install hold what its build host's \
             compiler and DPDK's configuration gave, so such an install of another CPU or \
             toolchain than the record's can digest otherwise as well: {}",
            portable(recorded)
        )
    } else {
        String::new()
    };
    let (opening, guard) = if x86 {
        ("Two routes go on".into(), "")
    } else {
        (
            std::format!("Where {GUARDED}, two routes go on"),
            ". The build compiles that guard against this install's headers, and the guard \
             admits no other machine",
        )
    };
    std::format!(
        "the installed headers (digest {digest}) differ from the ones {} records; read what \
         DPDK's configuration found on the host that built the install, the `found` and \
         `Has header` lines of that build's output, against the install's rte_build_config.h: a \
         library that a build host's discovery finds or misses changes a line of that header. \
         {opening}: build the install again on a host that holds the development files of the \
         record's host, with {}, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; or, \
         {REGENERATION}; {LINEAGE}{guard}{native}",
        record.display(),
        again(recorded)
    )
}
