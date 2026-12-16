//! An install record associates the install's header digest with the output generated from those headers and the [`Lineage`] recorded by the controlled native build.
//! Selection normalizes the install's include root, so a relocated install
//! matches the record of the same headers.

use std::path::{Path, PathBuf};
use std::string::{String, ToString};
use std::vec::Vec;
use std::{fs, io};

/// Stands in for the install's include root in a normalized target line.
pub const INCLUDE_ROOT: &str = "-I<includedir>";

/// The directory of install records under `src/generated`.
pub const INSTALLS: &str = "installs";

/// The directory of generated outputs under `src/generated`.
pub const OUTPUTS: &str = "outputs";

const TARGET: &str = "Target: ";
const SANITIZER: &str = "Sanitizer: ";
const HEADER_DIGEST: &str = "Header digest: ";
const OUTPUT: &str = "Output: ";
/// The lineage line prefixes, in [`Lineage::values`] order. A record with a
/// lineage holds each of them once with a nonempty value other than
/// `unrecorded` or `stale`.
const LINEAGE: [&str; 2] = ["Source: ", "Patches: "];
/// The line prefixes of one build's measurement. The build's receipt
/// `build.txt` holds these lines, and [`lineage`] refuses a record that
/// holds one.
const MEASUREMENT: [&str; 4] = ["Build inputs: ", "Compilers: ", "Configure: ", "Archive: "];

/// The controlled native build's record of an install's source and patch
/// set: `values[i]` is the value of the `LINEAGE[i]` line.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lineage {
    pub values: [String; 2],
}

/// One checked-in install record.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Install {
    /// The record file under [`INSTALLS`].
    pub record: PathBuf,
    /// The install's target line, as [`flags_line`] forms it.
    pub target: String,
    /// The digest of the install's headers at generation.
    pub header_digest: String,
    /// The name of the output under [`OUTPUTS`] the install's headers generate.
    pub output: String,
    /// The controlled build's lineage, or `None` for a record with no lineage line.
    pub lineage: Option<Lineage>,
}

/// The lineage `text` records, or `None` when the record carries no lineage line.
///
/// # Errors
///
/// [`lineage`] rejects [`MEASUREMENT`] lines because they measure a single build.
pub fn lineage(text: &str) -> Result<Option<Lineage>, String> {
    let starts = |prefix: &str| lines(text).any(|line| line.starts_with(prefix));
    if let Some(prefix) = MEASUREMENT.iter().find(|prefix| starts(prefix)) {
        return Err(std::format!(
            "the record holds a `{prefix}` line, which measures one build; a lineage holds the \
             `Source` and `Patches` lines alone, as \
             crates/spdk-sys/native/install.sh record writes them"
        ));
    }
    let lines: Vec<&str> = lines(text)
        .filter(|line| LINEAGE.iter().any(|prefix| line.starts_with(prefix)))
        .collect();
    if lines.is_empty() {
        return Ok(None);
    }
    let mut values = LINEAGE.map(|_| String::new());
    for (value, prefix) in values.iter_mut().zip(LINEAGE) {
        let found: Vec<&str> = lines
            .iter()
            .filter_map(|line| line.strip_prefix(prefix))
            .collect();
        match found.as_slice() {
            [""] => return Err(std::format!("the lineage line `{prefix}` is empty")),
            ["unrecorded" | "stale"] => {
                return Err(std::format!("the lineage line `{prefix}` names no digest"));
            }
            [one] => *value = one.to_string(),
            _ => {
                return Err(std::format!(
                    "the lineage records `{prefix}` {} times",
                    found.len()
                ));
            }
        }
    }
    Ok(Some(Lineage { values }))
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '\r'])
}

/// The target line an install record holds for an install of `target`
/// with `sanitizer` (`Some("address")` for an ASan install) whose ordered
/// pkg-config flags are `cflags`.
pub fn flags_line(target: &str, sanitizer: Option<&str>, cflags: &[String]) -> String {
    match sanitizer {
        Some(sanitizer) => std::format!(
            "{TARGET}{target}. {SANITIZER}{sanitizer}. Flags: {} -Inative",
            cflags.join(" ")
        ),
        None => std::format!("{TARGET}{target}. Flags: {} -Inative", cflags.join(" ")),
    }
}

/// `line` with its first `-I` token other than `-Inative`, the install's
/// include root, replaced by [`INCLUDE_ROOT`]; every other token stays as
/// recorded.
pub fn normalized(line: &str) -> String {
    let mut replaced = false;
    line.split(' ')
        .map(|token| {
            if !replaced && token.starts_with("-I") && token != "-Inative" {
                replaced = true;
                INCLUDE_ROOT.to_string()
            } else {
                token.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Checks that `cflags` opens with the install's include root `includedir`
/// and names it there alone, so the normalized line stands for the install.
pub fn include_root(cflags: &[String], includedir: &str) -> Result<(), String> {
    let root = std::format!("-I{includedir}");
    let roots = cflags.iter().filter(|flag| **flag == root).count();
    match (cflags.first().map(String::as_str), roots) {
        (Some(first), 1) if first == root => Ok(()),
        _ => Err(std::format!(
            "the install's flags {cflags:?} name its include root {root} {roots} times, \
             and the flags open with {:?}",
            cflags.first()
        )),
    }
}

/// A libdpdk install that links `-lasan` requires exactly one Rust sanitizer
/// selection: `address`, joined or as the two tokens `-Z sanitizer=address`.
pub fn sanitizer(native: &str, rust: &[String]) -> Result<Option<&'static str>, String> {
    if !native.split_whitespace().any(|token| token == "-lasan") {
        return Ok(None);
    }
    let mut sanitizers: Vec<&str> = Vec::new();
    let mut flags = rust.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        let value = match flag {
            "-Z" => flags
                .next()
                .and_then(|next| next.strip_prefix("sanitizer=")),
            _ => flag.strip_prefix("-Zsanitizer="),
        };
        sanitizers.extend(value.into_iter().flat_map(|list| list.split(',')));
    }
    match sanitizers.as_slice() {
        ["address"] => Ok(Some("address")),
        [] => Err(
            "the install's libdpdk links -lasan, so it was built with --enable-asan, \
             while the Rust flags select no sanitizer; build with \
             RUSTFLAGS=\"-Zsanitizer=address -Cforce-frame-pointers=yes\" and -Zbuild-std, \
             or select an ordinary install"
                .to_string(),
        ),
        other => Err(std::format!(
            "the install's libdpdk links -lasan while the Rust flags select sanitizers \
             {other:?}; it needs `address`, once"
        )),
    }
}

pub fn recorded(root: &Path) -> io::Result<Vec<Install>> {
    let mut recorded = Vec::new();
    for entry in fs::read_dir(root.join(INSTALLS))? {
        let record = entry?.path();
        let text = fs::read_to_string(&record)?;
        let line = |prefix: &str| {
            text.lines()
                .find(|line| line.starts_with(prefix))
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        std::format!("{} holds no `{prefix}` line", record.display()),
                    )
                })
        };
        let value = |prefix: &str| line(prefix).map(|line| line[prefix.len()..].to_string());
        let lineage = lineage(&text).map_err(|reason| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                std::format!("{}: {reason}", record.display()),
            )
        })?;
        recorded.push(Install {
            target: line(TARGET)?.to_string(),
            header_digest: value(HEADER_DIGEST)?,
            output: value(OUTPUT)?,
            record,
            lineage,
        });
    }
    recorded.sort();
    Ok(recorded)
}

/// Target-line selection tolerates relocation of the install's include root.
pub fn matching<'a>(wanted: &str, recorded: &'a [Install]) -> Vec<&'a Install> {
    let wanted = normalized(wanted);
    recorded
        .iter()
        .filter(|install| normalized(&install.target) == wanted)
        .collect()
}

/// The sanitizer `install`'s target line records, as [`flags_line`] writes
/// it: `Some("address")` for the record of an ASan install.
pub fn recorded_sanitizer(install: &Install) -> Option<&str> {
    let (_, configuration) = install.target.split_once(". ")?;
    let (sanitizer, _) = configuration.strip_prefix(SANITIZER)?.split_once(". ")?;
    Some(sanitizer)
}

/// Whether `install` is the record `name` of `target`, a target other than
/// the build host `host`, whose own build checks and links its install.
pub fn bindings_only(install: &Install, name: &str, target: &str, host: &str) -> bool {
    let of_target = std::format!("{TARGET}{target}. ");
    let named = install.record.file_name().is_some_and(|file| file == name);
    target != host && named && install.target.starts_with(&of_target)
}
