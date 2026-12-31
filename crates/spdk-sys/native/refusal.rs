//! What the build tells a builder whose install the install records turn down: the refusal of an
//! install that no record names, and of one whose headers digest otherwise than the record it
//! selects. Each text names the record or the flags and gives every route on that
//! `native/install.sh` and `regenerate.sh` take. The module reads no install and no record: the
//! build script decides the refusal and hands in what it read.

use std::path::Path;
use std::string::String;

/// The one target whose portable install the records name. `install.sh` and `regenerate.sh`
/// write records of the GNU triples alone, so the portable build serves no other x86-64 target.
const PORTABLE_TARGET: &str = "x86_64-unknown-linux-gnu";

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
/// portable install's flags name `-march=x86-64-v2` and select a shipped record on every x86-64
/// host, and `install.sh build` takes a prefix that is absent or empty alone. The portable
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
    let portable =
        of_the_portable_target(line) && line.split(' ').any(|flag| flag == "-march=x86-64-v2");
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
/// the target lines the checkout's records hold for `target`. A regeneration on a host with the
/// install writes its record. For [`PORTABLE_TARGET`] the portable install is a second route,
/// since each x86-64 host's portable install selects a shipped record of that target; another
/// x86-64 target, as a musl one, has no such record and is not sent to that build.
pub fn unrecorded(wanted: &str, target: &str, lines: &[&String]) -> String {
    let portable = if target == PORTABLE_TARGET {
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
/// routes on: a build on a host with the development files of the record's host, named with the
/// options the record's line shows, and a regeneration in a private checkout, which changes
/// that checkout's records alone and writes a record the build accepts. `install.sh record`
/// then writes the lineage of an install that the checkout's own `install.sh build` made; it
/// refuses an install made by hand and one of another patch set, so the text names it for that
/// install alone. A record whose flags name `-march=native` holds the headers
/// of one CPU's build, so for an install of [`PORTABLE_TARGET`] that selected such a record the
/// text names the portable build as well.
pub fn other_headers(digest: &str, record: &Path, recorded: &str) -> String {
    let native =
        of_the_portable_target(recorded) && recorded.split(' ').any(|flag| flag == "-march=native");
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
