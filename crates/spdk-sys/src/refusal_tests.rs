//! The texts of the build's two refusals of an install by its record, each held whole to words
//! written out here.

use std::path::Path;
use std::string::{String, ToString};

use crate::refusal::{other_headers, unrecorded};

/// The build of the portable install as each refusal names it.
const PORTABLE: &str = "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2 \
                        into a new, empty PREFIX";

/// The regeneration as the refusal of an install that no record names gives it: in a private
/// checkout, under the variable through which the script reads the install.
const REGENERATION: &str = "in a private checkout on a host with this install that \
                            crates/spdk-sys/regenerate.sh serves, run that script under the \
                            SPDK_PKG_CONFIG_PATH of this build, which writes the record this \
                            build reads";

/// An install that no record names is sent to a regeneration in a private checkout, under the
/// variable that names the install: the script reads `/usr/local/lib/pkgconfig` without it, and
/// a text that named the script alone sends the builder of an install at another prefix to a
/// record of another install. On x86-64, and there alone, the refusal also names the portable
/// build and the variable that selects its install, and says of that build what it rests on.
#[test]
fn an_install_no_record_names_is_sent_to_a_regeneration_and_on_x86_64_to_the_portable_build() {
    let arm = "Target: aarch64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
               -mcpu=neoverse-n1 -Inative";
    let held = "Target: aarch64-unknown-linux-gnu. Flags: -I/usr/local/include -include \
                rte_config.h -mcpu=neoverse-v1 -Inative"
        .to_string();
    assert_eq!(
        unrecorded(arm, "aarch64-unknown-linux-gnu", &[&held]),
        std::format!(
            "no install record names `Target: aarch64-unknown-linux-gnu. Flags: -I<includedir> \
             -include rte_config.h -mcpu=neoverse-n1 -Inative` (recorded for \
             aarch64-unknown-linux-gnu: [\"Target: aarch64-unknown-linux-gnu. Flags: \
             -I/usr/local/include -include rte_config.h -mcpu=neoverse-v1 -Inative\"]); \
             {REGENERATION}"
        )
    );
    let x86 = "Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
               -march=x86-64-v3 -mrtm -Inative";
    assert_eq!(
        unrecorded(x86, "x86_64-unknown-linux-gnu", &[]),
        std::format!(
            "no install record names `Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> \
             -include rte_config.h -march=x86-64-v3 -mrtm -Inative` (recorded for \
             x86_64-unknown-linux-gnu: []); {REGENERATION}, or build the portable install, \
             whose flags select a shipped record on a host where DPDK's configuration adds no \
             flag for the toolchain, with {PORTABLE}, and set SPDK_PKG_CONFIG_PATH to \
             PREFIX/lib/pkgconfig"
        )
    );
    // A sanitized install's portable build takes the sanitizer's option as well. A text that
    // named the plain portable build would send its builder to an install of no sanitizer.
    let sanitized = "Target: x86_64-unknown-linux-gnu. Sanitizer: address. Flags: \
                     -I<includedir> -include rte_config.h -march=native -mrtm -Inative";
    assert_eq!(
        unrecorded(sanitized, "x86_64-unknown-linux-gnu", &[]),
        std::format!(
            "no install record names `Target: x86_64-unknown-linux-gnu. Sanitizer: address. \
             Flags: -I<includedir> -include rte_config.h -march=native -mrtm -Inative` \
             (recorded for x86_64-unknown-linux-gnu: []); {REGENERATION}, or build the \
             portable install, whose flags select a shipped record on a host where DPDK's \
             configuration adds no flag for the toolchain, with \
             crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2 \
             --enable-asan into a new, empty PREFIX, and set SPDK_PKG_CONFIG_PATH to \
             PREFIX/lib/pkgconfig"
        )
    );
}

/// A refusal names a route only where the route can end in a build of the refused install.
/// Three installs have a remedy of their own or none, and a text that sent each to the
/// regeneration, or to the portable build, sends its builder round a loop:
///
/// - A portable install whose flags hold a word the portable record lacks, here the
///   `-mno-avx512f` that DPDK's configuration adds for a toolchain that fails its probe, is sent
///   to the regeneration and to no portable build: that build made this install, and made
///   again on the same host it gives the same flags.
/// - An AArch64 install of a core the CPU guard holds no rule for, a generic one and one of
///   Neoverse N2, is told of the guard and sent to no regeneration: the record would pass this
///   check and the build would stop at the guard.
/// - A target that no script writes a record of, a musl one, is told the two targets of the
///   records and sent to no script.
#[test]
fn an_install_that_no_script_serves_is_told_so_and_sent_round_no_loop() {
    let opening = |wanted: &str, target: &str| {
        std::format!("no install record names `{wanted}` (recorded for {target}: []); ")
    };
    let x86 = "x86_64-unknown-linux-gnu";
    let probed = "Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> -include \
                  rte_config.h -march=x86-64-v2 -mrtm -mno-avx512f -Inative";
    assert_eq!(
        unrecorded(probed, x86, &[]),
        std::format!(
            "{}this install is a portable one whose flags hold another word than the portable \
             record's, as where DPDK's configuration adds -mno-avx512f on a host whose \
             toolchain fails its probe, and the same build on this host gives the same flags; \
             {REGENERATION}",
            opening(probed, x86)
        )
    );
    let arm = "aarch64-unknown-linux-gnu";
    let guard = "the crate's CPU guard, crates/spdk-sys/native/cpu.c, holds a rule for an \
                 AArch64 install of Neoverse N1, V1 or V2 alone, and this install's flags name \
                 none of the three: a record that crates/spdk-sys/regenerate.sh wrote for this \
                 install would pass this check, and the build would stop at that guard, so no \
                 route goes on for an install of this core";
    for core in ["-march=armv8-a+crc", "-mcpu=neoverse-n2"] {
        let wanted = std::format!(
            "Target: aarch64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
             {core} -Inative"
        );
        assert_eq!(
            unrecorded(&wanted, arm, &[]),
            std::format!("{}{guard}", opening(&wanted, arm)),
            "{core}"
        );
    }
    let native = "Target: x86_64-unknown-linux-musl. Flags: -I<includedir> -include \
                  rte_config.h -march=native -mrtm -Inative";
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        assert_eq!(
            unrecorded(native, target, &[]),
            std::format!(
                "{}the install records name the targets aarch64-unknown-linux-gnu and \
                 x86_64-unknown-linux-gnu alone, and crates/spdk-sys/regenerate.sh writes a \
                 record of the one its host's machine names, so no regeneration writes a \
                 record of {target}: build the crate for one of those two targets",
                opening(native, target)
            )
        );
    }
}

/// The words of the refusal by the header digest behind the record's name, for a record whose
/// line shows the build's `options`: the first route names the build with them.
pub(crate) fn routes(options: &str) -> String {
    std::format!(
        " records; read what DPDK's configuration found on the host that built the install, \
         the `found` and `Has header` lines of that build's output, against the install's \
         rte_build_config.h: a library that a build host's discovery finds or misses changes a \
         line of that header. Two routes go on: build the install again on a host that holds \
         the development files of the record's host, with \
         crates/spdk-sys/native/install.sh build PREFIX{options} into a new, empty PREFIX, \
         with each further option the install's own build took, and set SPDK_PKG_CONFIG_PATH \
         to PREFIX/lib/pkgconfig; or, in a private checkout on a host that \
         crates/spdk-sys/regenerate.sh serves, run that script against this install, which \
         writes the record this build reads; where crates/spdk-sys/native/install.sh build of \
         that checkout made the install, crates/spdk-sys/native/install.sh record with the \
         install's prefix then writes its lineage into that record"
    )
}

/// An install whose headers digest otherwise than its record's is told the record, the header
/// that holds what the build host's library discovery found, and both routes on. The second
/// route ends at the regeneration, and names `install.sh record` for an install of the
/// checkout's own `install.sh build` alone: a text that sent every builder on to `record`
/// sends the one of an install made by hand to a step that refuses it. The portable
/// build is named for an x86-64 record of a `-march=native` install alone: the portable
/// record's install and an AArch64 install have no such second cause. The sentence names what
/// the digest of such an install rests on, its build host's compiler and configuration, and
/// claims no rule by the CPU alone. For the sanitized record
/// of such an install the portable build is named with `--enable-asan`. The first route names
/// the build that gives an install of the record's kind: with `--enable-asan` for each
/// sanitized record, with `--target-arch=x86-64-v2` for each portable one, with both for the
/// portable sanitized one and bare for a plain native one. A text that named the bare build
/// for every record would send the builder of a sanitized or a portable install to a build
/// whose install selects another record.
#[test]
fn an_install_of_other_headers_is_sent_to_the_build_host_s_lookups_and_both_routes() {
    let digest = "1".repeat(64);
    let opening = std::format!("the installed headers (digest {digest}) differ from the ones ");
    let native = std::format!(
        ". On x86-64 the headers of a -march=native install hold what its build host's compiler \
         and DPDK's configuration gave, so such an install of another CPU or toolchain than the \
         record's digests otherwise as well: {PORTABLE} builds the portable install"
    );
    let line = |target: &str, core: &str| -> String {
        std::format!(
            "Target: {target}. Flags: -I/usr/local/include -include rte_config.h {core} -Inative"
        )
    };
    let (arm, x86) = ("aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu");
    let sanitized = ". On x86-64 the headers of a -march=native install hold what its build \
                     host's compiler and DPDK's configuration gave, so such an install of \
                     another CPU or toolchain than the record's digests otherwise as well: \
                     crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2 \
                     --enable-asan into a new, empty PREFIX builds the portable install";
    let asan = |target: &str, core: &str| -> String {
        std::format!(
            "Target: {target}. Sanitizer: address. Flags: -I/opt/spdk-v25.05.1-asan/include \
             -include rte_config.h {core} -Inative"
        )
    };
    // The record, its target line, the options of the first route's build and the sentence on
    // the portable build.
    for (record, recorded, options, named) in [
        (
            "src/generated/installs/x86_64-unknown-linux-gnu-native-asan",
            asan(x86, "-march=native -mrtm"),
            " --enable-asan",
            sanitized,
        ),
        (
            "src/generated/installs/aarch64-unknown-linux-gnu-neoverse-v2",
            line(arm, "-mcpu=neoverse-v2"),
            "",
            "",
        ),
        (
            "src/generated/installs/aarch64-unknown-linux-gnu-neoverse-v2-asan",
            asan(arm, "-mcpu=neoverse-v2"),
            " --enable-asan",
            "",
        ),
        (
            "src/generated/installs/x86_64-unknown-linux-gnu-native",
            line(x86, "-march=native -mrtm"),
            "",
            native.as_str(),
        ),
        (
            "src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2",
            line(x86, "-march=x86-64-v2 -mrtm"),
            " --target-arch=x86-64-v2",
            "",
        ),
        (
            "src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2-asan",
            asan(x86, "-march=x86-64-v2 -mrtm"),
            " --target-arch=x86-64-v2 --enable-asan",
            "",
        ),
        (
            "src/generated/installs/aarch64-unknown-linux-gnu-native",
            line(arm, "-march=native"),
            "",
            "",
        ),
        (
            "src/generated/installs/x86_64-unknown-linux-gnu-native-tuned",
            line(x86, "-march=native-tuned -mrtm"),
            "",
            "",
        ),
    ] {
        assert_eq!(
            other_headers(&digest, Path::new(record), &recorded),
            std::format!("{opening}{record}{}{named}", routes(options)),
            "{record}"
        );
    }
}
