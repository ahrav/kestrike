//! What the build tells a builder whose install the install records turn down: the refusal of an
//! install that no record names, and of one whose headers digest otherwise than the record it
//! selects. Each text names the record or the flags and gives every route on that
//! `native/install.sh` and `regenerate.sh` take. The module reads no install and no record: the
//! build script decides the refusal and hands in what it read.

use std::path::Path;
use std::string::String;

/// The build of the portable x86-64 install for an install of the target line `line`. The
/// portable install's flags name `-march=x86-64-v2` and select a shipped record on every x86-64
/// host, and `install.sh build` takes a prefix that is absent or empty alone. A sanitized
/// install's line holds ` Sanitizer: address. `, and its portable build takes `--enable-asan`
/// as well: the portable sanitized install selects a record of its own, and the build named
/// without that option gives an install of no sanitizer.
fn portable(line: &str) -> String {
    let sanitized = match line.contains(" Sanitizer: address. ") {
        true => " --enable-asan",
        false => "",
    };
    std::format!(
        "crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2{sanitized} into \
         a new, empty PREFIX"
    )
}

/// The refusal of an install of `target` whose flags line `wanted` no record names. `lines` are
/// the target lines the checkout's records hold for `target`. A regeneration on a host with the
/// install writes its record. On x86-64 the portable install is a second route, since each
/// x86-64 host's portable install selects a shipped record.
pub fn unrecorded(wanted: &str, target: &str, lines: &[&String]) -> String {
    let portable = if target.starts_with("x86_64-") {
        std::format!(
            ", or build the portable install, whose record the portable install of every \
             x86-64 host selects, with {}, and set SPDK_PKG_CONFIG_PATH to \
             PREFIX/lib/pkgconfig",
            portable(wanted)
        )
    } else {
        String::new()
    };
    std::format!(
        "no install record names `{wanted}` (recorded for {target}: {lines:?}); run \
         crates/spdk-sys/regenerate.sh on a host with this install{portable}"
    )
}

/// The refusal of an install whose headers digest `digest`, another value than `record` holds
/// for the target line `recorded`, which the install's flags selected. DPDK's configuration
/// writes what it finds on the build host into `rte_build_config.h`, a header the digest covers,
/// so the text sends the builder to that header and to the build's detections and names both
/// routes on: a build on a host with the development files of the record's host, and a
/// regeneration in a private checkout, which changes that checkout's records alone. A record
/// whose flags name `-march=native` holds the headers of one CPU's build, so for an x86-64
/// install that selected such a record the text names the portable build as well.
pub fn other_headers(digest: &str, record: &Path, recorded: &str) -> String {
    let native = recorded.starts_with("Target: x86_64-")
        && recorded.split(' ').any(|flag| flag == "-march=native");
    let portable = if native {
        std::format!(
            ". On x86-64 a -march=native install of another CPU than the record's digests \
             otherwise as well: {} builds the portable install",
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
         of the record's host, with crates/spdk-sys/native/install.sh build PREFIX into a new, \
         empty PREFIX, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; or, in a private \
         checkout on a host that crates/spdk-sys/regenerate.sh serves, run that script against \
         this install and then crates/spdk-sys/native/install.sh record with the install's \
         prefix{portable}",
        record.display()
    )
}
