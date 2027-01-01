//! What the build tells a builder whose install the install records turn down: the refusal of an
//! install that no record names, and of one whose headers digest otherwise than the record it
//! selects. Each text names the record or the flags and gives each route on that
//! `native/install.sh` and `regenerate.sh` take for that install, and for an install that neither
//! script serves it says so and names none. The module reads no install and no record: the
//! build script decides the refusal and hands in what it read.

use std::path::Path;
use std::string::String;

/// The one target whose portable install the records name. `install.sh` and `regenerate.sh`
/// write records of the GNU triples alone, so the portable build serves no other x86-64 target.
const PORTABLE_TARGET: &str = "x86_64-unknown-linux-gnu";

/// The targets of the install records. `install.sh` and `regenerate.sh` each write the record
/// of the one of these two that the machine they run on names, and of no other target.
const RECORDED_TARGETS: [&str; 2] = ["aarch64-unknown-linux-gnu", PORTABLE_TARGET];

/// The flags by which an AArch64 install names a core that the crate's CPU guard,
/// `native/cpu.c`, holds a rule for. The build compiles that guard against the install's
/// headers and stops at it for an install of another core, whatever record names the install.
const GUARDED_CORES: [&str; 3] = [
    "-mcpu=neoverse-n1",
    "-mcpu=neoverse-v1",
    "-mcpu=neoverse-v2",
];

/// The flag by which an install names the portable x86-64 core.
const PORTABLE_CORE: &str = "-march=x86-64-v2";

/// The regeneration that writes the record of the refused install. `regenerate.sh` reads the
/// install through `SPDK_PKG_CONFIG_PATH`, as the build does, and through
/// `/usr/local/lib/pkgconfig` where the variable is unset, so the text names the variable; it
/// writes into the checkout it runs in, so the text names a private one.
const REGENERATION: &str = "in a private checkout on a host with this install that \
                            crates/spdk-sys/regenerate.sh serves, run that script under the \
                            SPDK_PKG_CONFIG_PATH of this build, which writes the record this \
                            build reads";

/// Whether one of the words of the target line `line` is `flag`.
fn names(line: &str, flag: &str) -> bool {
    line.split(' ').any(|word| word == flag)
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

/// The build of the portable x86-64 install for an install of the target line `line`. The
/// portable install's flags name `-march=x86-64-v2`, and `install.sh build` takes a prefix that
/// is absent or empty alone. The portable
/// build of a sanitized install takes `--enable-asan` as well: the portable sanitized install
/// selects a record of its own, and the build named without that option gives an install of no
/// sanitizer.
fn portable(line: &str) -> String {
    std::format!(
        "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2{} into a new, \
         empty PREFIX",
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
        "crates/spdk-sys/native/install.sh build PREFIX{core}{} into a new, empty PREFIX, with \
         each further option the install's own build took",
        sanitizer(line)
    )
}

/// The refusal of an install of `target` whose flags line `wanted` no record names. `lines` are
/// the target lines the checkout's records hold for `target`. The text gives the routes that
/// can end in a build of that install, and says so where none can:
///
/// - A target outside [`RECORDED_TARGETS`], as a musl one, has no record and no script that
///   writes one, so the text names no regeneration and no build of an install.
/// - An AArch64 install whose flags name none of [`GUARDED_CORES`], as a generic one or one of
///   Neoverse N2, would pass this check with a regenerated record and stop at the CPU guard, so
///   the text names the guard and no regeneration.
/// - An install of [`PORTABLE_TARGET`] whose flags name [`PORTABLE_CORE`] is a portable install
///   already. Its flags hold a word the portable record lacks, as the `-mno-avx512f` that DPDK's
///   configuration adds where its probe of the toolchain fails, and the same build on that host
///   gives the same flags, so the text names [`REGENERATION`] and no portable build.
/// - Every other install is sent to [`REGENERATION`], and one of [`PORTABLE_TARGET`] to the
///   portable build as well, whose flags select a shipped record unless the configuration adds
///   such a word.
pub fn unrecorded(wanted: &str, target: &str, lines: &[&String]) -> String {
    let route = if !RECORDED_TARGETS.contains(&target) {
        std::format!(
            "the install records name the targets {} and {} alone, and \
             crates/spdk-sys/regenerate.sh writes a record of the one its host's machine names, \
             so no regeneration writes a record of {target}: build the crate for one of those \
             two targets",
            RECORDED_TARGETS[0],
            RECORDED_TARGETS[1]
        )
    } else if target != PORTABLE_TARGET && !GUARDED_CORES.iter().any(|core| names(wanted, core)) {
        "the crate's CPU guard, crates/spdk-sys/native/cpu.c, holds a rule for an AArch64 install \
         of Neoverse N1, V1 or V2 alone, and this install's flags name none of the three: a \
         record that crates/spdk-sys/regenerate.sh wrote for this install would pass this \
         check, and the build would stop at that guard, so no route goes on for an install of \
         this core"
            .into()
    } else if target == PORTABLE_TARGET && names(wanted, PORTABLE_CORE) {
        std::format!(
            "this install is a portable one whose flags hold another word than the portable \
             record's, as where DPDK's configuration adds -mno-avx512f on a host whose \
             toolchain fails its probe, and the same build on this host gives the same flags; \
             {REGENERATION}"
        )
    } else if target == PORTABLE_TARGET {
        std::format!(
            "{REGENERATION}, or build the portable install, whose flags select a shipped \
             record on a host where DPDK's configuration adds no flag for the toolchain, with \
             {}, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig",
            portable(wanted)
        )
    } else {
        REGENERATION.into()
    };
    std::format!("no install record names `{wanted}` (recorded for {target}: {lines:?}); {route}")
}

/// The refusal of an install whose headers digest `digest`, another value than `record` holds
/// for the target line `recorded`, which the install's flags selected. DPDK's configuration
/// writes what it finds on the build host into `rte_build_config.h`, a header the digest covers,
/// so the text sends the builder to that header and to the build's detections and names both
/// routes on: a build on a host with the development files of the record's host, named with the
/// options the record's line shows, and a regeneration in a private checkout, which changes
/// that checkout's records alone and writes a record the build accepts. `install.sh record`
/// then writes the lineage of an install that the checkout's own `install.sh build` made; it
/// refuses an install made by hand and one of another patch set, so the text names it for that
/// install alone. A record whose flags name `-march=native` holds the headers that one build
/// host's compiler and configuration gave, so for an install of [`PORTABLE_TARGET`] that
/// selected such a record the text names the portable build as well: the digests agree where
/// the two builds wrote the same bytes, on whatever CPU each ran.
pub fn other_headers(digest: &str, record: &Path, recorded: &str) -> String {
    let native = of_the_portable_target(recorded) && names(recorded, "-march=native");
    let portable = if native {
        std::format!(
            ". On x86-64 the headers of a -march=native install hold what its build host's \
             compiler and DPDK's configuration gave, so such an install of another CPU or \
             toolchain than the record's digests otherwise as well: {} builds the portable \
             install",
            portable(recorded)
        )
    } else {
        String::new()
    };
    std::format!(
        "the installed headers (digest {digest}) differ from the ones {} records; read what \
         DPDK's configuration found on the host that built the install, the `found` and \
         `Has header` lines of that build's output, against the install's rte_build_config.h: a \
         library that a build host's discovery finds or misses changes a line of that header. \
         Two routes go on: build the install again on a host that holds the development files \
         of the record's host, with {}, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; \
         or, in a private checkout on a host that crates/spdk-sys/regenerate.sh serves, run \
         that script against this install, which writes the record this build reads; where \
         crates/spdk-sys/native/install.sh build of that checkout made the install, \
         crates/spdk-sys/native/install.sh record with the install's prefix then writes its \
         lineage into that record{portable}",
        record.display(),
        again(recorded)
    )
}
