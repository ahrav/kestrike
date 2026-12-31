//! The texts of the build's two refusals of an install by its record, each held whole to words
//! written out here.

use std::path::Path;
use std::string::{String, ToString};

use crate::refusal::{other_headers, unrecorded};

/// The build of the portable install as each refusal names it.
const PORTABLE: &str = "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2 \
                        into a new, empty PREFIX";

/// An install that no record names is sent to a regeneration on its host. On x86-64, and there
/// alone, the refusal also names the portable build and the variable that selects its install.
#[test]
fn an_install_no_record_names_is_sent_to_a_regeneration_and_on_x86_64_to_the_portable_build() {
    let arm = "Target: aarch64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
               -mcpu=neoverse-n1 -Inative";
    let held = "Target: aarch64-unknown-linux-gnu. Flags: -I/usr/local/include -include \
                rte_config.h -mcpu=neoverse-v1 -Inative"
        .to_string();
    assert_eq!(
        unrecorded(arm, "aarch64-unknown-linux-gnu", &[&held]),
        "no install record names `Target: aarch64-unknown-linux-gnu. Flags: -I<includedir> \
         -include rte_config.h -mcpu=neoverse-n1 -Inative` (recorded for \
         aarch64-unknown-linux-gnu: [\"Target: aarch64-unknown-linux-gnu. Flags: \
         -I/usr/local/include -include rte_config.h -mcpu=neoverse-v1 -Inative\"]); run \
         crates/spdk-sys/regenerate.sh on a host with this install"
    );
    let x86 = "Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> -include rte_config.h \
               -march=x86-64-v3 -mrtm -Inative";
    assert_eq!(
        unrecorded(x86, "x86_64-unknown-linux-gnu", &[]),
        std::format!(
            "no install record names `Target: x86_64-unknown-linux-gnu. Flags: -I<includedir> \
             -include rte_config.h -march=x86-64-v3 -mrtm -Inative` (recorded for \
             x86_64-unknown-linux-gnu: []); run crates/spdk-sys/regenerate.sh on a host with \
             this install, or build the portable install, whose record the portable install of \
             every x86-64 host selects, with {PORTABLE}, and set SPDK_PKG_CONFIG_PATH to \
             PREFIX/lib/pkgconfig"
        )
    );
    // Another x86-64 target than the one the portable records name is sent to no portable
    // build: the scripts write records of the GNU triples alone. A text that read the
    // architecture alone names a build whose install no record of that target can name.
    let musl = unrecorded(x86, "x86_64-unknown-linux-musl", &[]);
    assert!(musl.ends_with("on a host with this install"), "{musl}");
    // A sanitized install's portable build takes the sanitizer's option as well. A text that
    // named the plain portable build would send its builder to an install of no sanitizer.
    let sanitized = "Target: x86_64-unknown-linux-gnu. Sanitizer: address. Flags: \
                     -I<includedir> -include rte_config.h -march=native -mrtm -Inative";
    assert_eq!(
        unrecorded(sanitized, "x86_64-unknown-linux-gnu", &[]),
        "no install record names `Target: x86_64-unknown-linux-gnu. Sanitizer: address. Flags: \
         -I<includedir> -include rte_config.h -march=native -mrtm -Inative` (recorded for \
         x86_64-unknown-linux-gnu: []); run crates/spdk-sys/regenerate.sh on a host with this \
         install, or build the portable install, whose record the portable install of every \
         x86-64 host selects, with crates/spdk-sys/native/install.sh build PREFIX \
         --target-arch=x86-64-v2 --enable-asan into a new, empty PREFIX, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig"
    );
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
/// record's install and an AArch64 install have no such second cause. For the sanitized record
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
        ". On x86-64 a -march=native install of another CPU than the record's digests otherwise \
         as well: {PORTABLE} builds the portable install"
    );
    let line = |target: &str, core: &str| -> String {
        std::format!(
            "Target: {target}. Flags: -I/usr/local/include -include rte_config.h {core} -Inative"
        )
    };
    let (arm, x86) = ("aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu");
    let sanitized = ". On x86-64 a -march=native install of another CPU than the record's digests \
                     otherwise as well: crates/spdk-sys/native/install.sh build PREFIX \
                     --target-arch=x86-64-v2 --enable-asan into a new, empty PREFIX builds the \
                     portable install";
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
