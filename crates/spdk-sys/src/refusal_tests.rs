//! The texts of the build's two refusals of an install by its record, each held whole to words
//! written out here.

use std::path::Path;
use std::string::{String, ToString};

use crate::refusal::{other_headers, unrecorded};

/// The build of the portable install as each refusal names it, with the `option` of a
/// sanitized install: the command, what it builds, the condition under which that install
/// selects a record, and the variable that selects the install.
fn portable(option: &str) -> String {
    std::format!(
        "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2{option}, where \
         PREFIX is another absolute path, absent or an empty directory, builds the portable \
         install, which selects a shipped record where its flags are that record's; set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig"
    )
}

/// The regeneration as each refusal gives it: in a private checkout, with the variable
/// through which the script reads the install naming the refused install's metadata.
const REGENERATION: &str = "in a private checkout on a host that \
                            crates/spdk-sys/regenerate.sh serves, run that script with \
                            SPDK_PKG_CONFIG_PATH naming this install's metadata, as this build \
                            read it (the script reads /usr/local/lib/pkgconfig where that \
                            variable is unset): it writes this install's record into that \
                            checkout";

/// The condition of the CPU guard as each refusal of an AArch64 install states it.
const GUARDED: &str = "this install's rte_build_config.h defines RTE_MACHINE as neoverse-n1, \
                       neoverse-v1 or neoverse-v2, the machines that the crate's CPU guard, \
                       crates/spdk-sys/native/cpu.c, holds a rule for";

/// What each refusal says of the guard behind the routes of an AArch64 install.
const ADMITS: &str = "the build compiles that guard against this install's headers, and the \
                      guard admits no other machine";

/// The opening of the refusal of an install of `target` whose line `wanted` no record names,
/// where the checkout holds no record of that target.
fn opening(wanted: &str, target: &str) -> String {
    std::format!("no install record names `{wanted}` (recorded for {target}: []); ")
}

/// An install that no record names is sent to a regeneration in a private checkout, with the
/// variable naming the refused install's metadata: the script reads
/// `/usr/local/lib/pkgconfig` without it, and a text that named the script alone, or the
/// variable for the build alone, sends the builder of an install at another prefix to a record
/// of another install. An AArch64 install is sent there under the condition of the CPU guard,
/// which reads the machine that the install's header defines: the rows are an install of
/// Neoverse N1, one of `-mcpu=neoverse-v1+crypto`, which DPDK's configuration writes for a
/// header of the machine `neoverse-v1`, and a generic one, and each gets the one text. A text
/// that held the guard to three exact `-mcpu` words tells the second install that no route
/// goes on, and the guard admits it. On x86-64, and there alone, the refusal also names the
/// portable build with the condition under which its install selects a record, and for a
/// sanitized install with the sanitizer's option: a text that named the plain portable build
/// sends that builder to an install of no sanitizer. A native install whose flags hold a word
/// more than the native record's, with that record among the lines, gets the same two routes,
/// as `install.sh record` names them where the record of the install's core holds other
/// flags: a text that named the regeneration alone there gives two instructions for one
/// mismatch.
#[test]
fn an_install_no_record_names_is_sent_to_a_regeneration_and_on_x86_64_to_the_portable_build() {
    let arm = "aarch64-unknown-linux-gnu";
    let held = "Target: aarch64-unknown-linux-gnu. Flags: -I/usr/local/include -include \
                rte_config.h -mcpu=neoverse-v1 -Inative"
        .to_string();
    for core in [
        "-mcpu=neoverse-n1",
        "-mcpu=neoverse-v1+crypto",
        "-march=armv8-a+crc",
    ] {
        let wanted = std::format!(
            "Target: aarch64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
             {core} -Inative"
        );
        assert_eq!(
            unrecorded(&wanted, arm, &[&held]),
            std::format!(
                "no install record names `{wanted}` (recorded for aarch64-unknown-linux-gnu: \
                 [\"Target: aarch64-unknown-linux-gnu. Flags: -I/usr/local/include -include \
                 rte_config.h -mcpu=neoverse-v1 -Inative\"]); where {GUARDED}, {REGENERATION}; \
                 {ADMITS}"
            ),
            "{core}"
        );
    }
    let x86 = "x86_64-unknown-linux-gnu";
    let newer = "Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
                 -march=x86-64-v3 -mrtm -Inative";
    assert_eq!(
        unrecorded(newer, x86, &[]),
        std::format!("{}{REGENERATION}; or {}", opening(newer, x86), portable(""))
    );
    let sanitized = "Target: x86_64-unknown-linux-gnu. Sanitizer: address. Flags: \
                     -I<includedir> -include rte_config.h -march=native -mrtm -Inative";
    assert_eq!(
        unrecorded(sanitized, x86, &[]),
        std::format!(
            "{}{REGENERATION}; or {}",
            opening(sanitized, x86),
            portable(" --enable-asan")
        )
    );
    let native = "Target: x86_64-unknown-linux-gnu. Flags: -I/usr/local/include -include \
                  rte_config.h -march=native -mrtm -Inative"
        .to_string();
    let further = "Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> -include \
                   rte_config.h -march=native -mrtm -DNDEBUG -Inative";
    assert_eq!(
        unrecorded(further, x86, &[&native]),
        std::format!(
            "no install record names `{further}` (recorded for x86_64-unknown-linux-gnu: \
             [\"Target: x86_64-unknown-linux-gnu. Flags: -I/usr/local/include -include \
             rte_config.h -march=native -mrtm -Inative\"]); {REGENERATION}; or {}",
            portable("")
        )
    );
}

/// A refusal names a route with the condition under which it applies, and names none where
/// neither script serves the install. A text that sent each of these installs to the
/// regeneration, or to the portable build, sends its builder round a loop:
///
/// - A portable install whose flags line no record holds is sent to the regeneration and to no
///   portable build: it is a portable install already. Its flags are those of the pinned DPDK
///   on a toolchain that fails the configuration's probe, in the order that configuration
///   writes them, `-mno-avx512f` ahead of `-mrtm`. The text says that no record holds the
///   line and gives no cause. A text that kept the portable build from one line written out
///   in another order names that build for this install.
/// - Flags that name no core are flags the regeneration refuses. The x86-64 install of such
///   flags is sent to the portable build, whose flags name one, and to no regeneration; the
///   AArch64 one is told that no route goes on. A text that named the regeneration for every
///   recorded target sends both to a script that stops at its first read of the flags.
/// - A target that no script writes a record of, a musl one, is told the two targets of the
///   records and sent to no script.
#[test]
fn an_install_that_no_script_serves_is_told_so_and_sent_round_no_loop() {
    let x86 = "x86_64-unknown-linux-gnu";
    let probed = "Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> -include \
                  rte_config.h -march=x86-64-v2 -mno-avx512f -mrtm -Inative";
    let told = unrecorded(probed, x86, &[]);
    assert_eq!(
        told,
        std::format!(
            "{}this install's flags name the portable core, -march=x86-64-v2, and no record \
             holds this flags line; {REGENERATION}",
            opening(probed, x86)
        )
    );
    assert!(!told.contains("--target-arch"), "{told}");
    let coreless = "this install's flags name no -mcpu or -march core, and \
                    crates/spdk-sys/regenerate.sh refuses an install whose flags name none";
    let bare = "Target: x86_64-unknown-linux-gnu. Flags: -I/opt/spdk/include -include \
                rte_config.h -Inative";
    let told = unrecorded(bare, x86, &[]);
    assert_eq!(
        told,
        std::format!("{}{coreless}; {}", opening(bare, x86), portable(""))
    );
    assert!(!told.contains("regenerate.sh serves"), "{told}");
    let arm = "aarch64-unknown-linux-gnu";
    let bare = "Target: aarch64-unknown-linux-gnu. Flags: -I/opt/spdk/include -include \
                rte_config.h -Inative";
    assert_eq!(
        unrecorded(bare, arm, &[]),
        std::format!(
            "{}{coreless}, so no route goes on for this install",
            opening(bare, arm)
        )
    );
    let native = "Target: x86_64-unknown-linux-musl. Flags: -I<includedir> -include \
                  rte_config.h -march=native -mrtm -Inative";
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        assert_eq!(
            unrecorded(native, target, &[]),
            std::format!(
                "{}the install records name the targets aarch64-unknown-linux-gnu and \
                 x86_64-unknown-linux-gnu alone, and crates/spdk-sys/regenerate.sh writes a \
                 record of the GNU target that its host's machine names, so no regeneration \
                 writes a record of {target}: build the crate for one of those two targets",
                opening(native, target)
            )
        );
    }
}

/// The words of the refusal by the header digest behind the name of the record `record`, for
/// a record whose line shows the build's `options`: the first route names the build with
/// them, and for a record of AArch64 both routes stand under the condition of the CPU guard.
pub(crate) fn routes(record: &str, options: &str) -> String {
    let (opening, guard) = match record.starts_with("aarch64-") {
        true => (
            std::format!("Where {GUARDED}, two routes go on"),
            ". The build compiles that guard against this install's headers, and the guard \
             admits no other machine",
        ),
        false => ("Two routes go on".to_string(), ""),
    };
    std::format!(
        " records; read what DPDK's configuration found on the host that built the install, \
         the `found` and `Has header` lines of that build's output, against the install's \
         rte_build_config.h: a library that a build host's discovery finds or misses changes a \
         line of that header. {opening}: build the install again on a host that holds \
         the development files of the record's host, with \
         crates/spdk-sys/native/install.sh build PREFIX{options}, where PREFIX is another \
         absolute path, absent or an empty directory, \
         with each further option the install's own build took, and set SPDK_PKG_CONFIG_PATH \
         to PREFIX/lib/pkgconfig; or, {REGENERATION}; where that checkout holds the pins, the \
         patch set and the build inputs that this install's build recorded in \
         PREFIX/share/spdk-sys/build.txt, and the install measures as that file records, \
         crates/spdk-sys/native/install.sh record with the install's prefix then writes its \
         lineage into that record{guard}"
    )
}

/// An install whose headers digest otherwise than its record's is told the record, the header
/// that holds what the build host's library discovery found, and both routes on. The second
/// route is the regeneration with the variable naming this install's metadata, and names
/// `install.sh record` under its condition, the pins, the patch set and the build inputs the
/// install's build recorded: a text that sent every builder on to `record` sends the one of an
/// install that holds no build record to a step that refuses it, and one that asked for
/// the checkout that built the install turns away an identical checkout that `record` serves.
/// For a record of AArch64 both routes stand under the condition of the CPU guard: a text that
/// gave them outright sends the builder of a generic install, which selected a record that a
/// regeneration once wrote for it and whose headers then changed, to a build and to a
/// regeneration behind each of which the guard refuses that install. The portable
/// build is named for an x86-64 record of a `-march=native` install alone: the portable
/// record's install and an AArch64 install have no such second cause. The sentence names what
/// the digest of such an install rests on, its build host's compiler and configuration, says
/// that it can differ and claims no rule by the CPU alone. For the sanitized record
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
    let native = |option: &str| {
        std::format!(
            ". On x86-64 the headers of a -march=native install hold what its build host's \
             compiler and DPDK's configuration gave, so such an install of another CPU or \
             toolchain than the record's can digest otherwise as well: {}",
            portable(option)
        )
    };
    let line = |target: &str, core: &str| -> String {
        std::format!(
            "Target: {target}. Flags: -I/usr/local/include -include rte_config.h {core} -Inative"
        )
    };
    let (arm, x86) = ("aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu");
    let asan = |target: &str, core: &str| -> String {
        std::format!(
            "Target: {target}. Sanitizer: address. Flags: -I/opt/spdk-v25.05.1-asan/include \
             -include rte_config.h {core} -Inative"
        )
    };
    // The record's name, its target line, the options of the first route's build and the
    // sentence on the portable build.
    for (record, recorded, options, named) in [
        (
            "x86_64-unknown-linux-gnu-native-asan",
            asan(x86, "-march=native -mrtm"),
            " --enable-asan",
            native(" --enable-asan"),
        ),
        (
            "aarch64-unknown-linux-gnu-neoverse-v2",
            line(arm, "-mcpu=neoverse-v2"),
            "",
            String::new(),
        ),
        (
            "aarch64-unknown-linux-gnu-neoverse-v2-asan",
            asan(arm, "-mcpu=neoverse-v2"),
            " --enable-asan",
            String::new(),
        ),
        (
            "aarch64-unknown-linux-gnu-armv8-a+crc",
            line(arm, "-march=armv8-a+crc"),
            "",
            String::new(),
        ),
        (
            "x86_64-unknown-linux-gnu-native",
            line(x86, "-march=native -mrtm"),
            "",
            native(""),
        ),
        (
            "x86_64-unknown-linux-gnu-x86-64-v2",
            line(x86, "-march=x86-64-v2 -mrtm"),
            " --target-arch=x86-64-v2",
            String::new(),
        ),
        (
            "x86_64-unknown-linux-gnu-x86-64-v2-asan",
            asan(x86, "-march=x86-64-v2 -mrtm"),
            " --target-arch=x86-64-v2 --enable-asan",
            String::new(),
        ),
        (
            "aarch64-unknown-linux-gnu-native",
            line(arm, "-march=native"),
            "",
            String::new(),
        ),
        (
            "x86_64-unknown-linux-gnu-native-tuned",
            line(x86, "-march=native-tuned -mrtm"),
            "",
            String::new(),
        ),
    ] {
        let file = std::format!("src/generated/installs/{record}");
        assert_eq!(
            other_headers(&digest, Path::new(&file), &recorded),
            std::format!("{opening}{file}{}{named}", routes(record, options)),
            "{record}"
        );
    }
}
