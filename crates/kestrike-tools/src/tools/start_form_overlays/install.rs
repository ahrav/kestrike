//! The native install a row's build asks for. The build script of a start tree compares the raw
//! digest of the install's headers with the install record it selects, where `HEAD`'s takes the
//! digest with the install's prefix replaced by the record's, so an install that `HEAD` builds on
//! can be one a start tree refuses. [`taken`] applies `HEAD`'s header-digest rule to the records
//! of the start tree and, for a record the rule matches, states the raw digest in the scratch
//! start tree's record, so the start tree's script passes its digest comparison for such an
//! install, and for no other, and keeps each other check of its own. That is the one rule of
//! `HEAD`'s that the tool applies: it runs nothing more of `HEAD`'s selection of an install, and
//! it compares nothing with `HEAD`'s own records.
//!
//! The tool selects no record itself. It takes the digest by `HEAD`'s rule against each record of
//! the start tree, with the words `native-install answer` gives for the install and the prefix that
//! `record_prefix` of the tool `native-install` reads from the record's target line, and a record
//! whose stated digest is that digest is one `HEAD`'s rule takes the install for. The start tree's
//! script then selects its record by its own rule.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;

use super::table::Install;
use crate::environ::{Environ, get};
use crate::git::spawned;
use crate::measure::sha256::is_hex;
use crate::tools::native_install;
use crate::tools::native_install::digest::record_prefix;

/// The variable that names the install's metadata directory, and the directory the build script
/// reads where the variable is unset.
const METADATA: (&str, &str) = ("SPDK_PKG_CONFIG_PATH", "/usr/local/lib/pkgconfig");

/// The opening of the record's line that states the header digest.
const STATED: &str = "Header digest: ";

/// The opening of the record's target line, which states the flags the record was taken with.
const TARGET: &str = "Target: ";

/// The words of `pkg-config`'s answer to `query` over `directory`, by the reader of the tool
/// `native-install`, which is the build script's.
fn answered(directory: &OsStr, query: &[&str]) -> Result<Vec<String>, String> {
    let mut words = vec![OsString::from("answer"), directory.to_owned()];
    words.extend(query.iter().map(OsString::from));
    let lines = native_install::answer(&words).map_err(|stop| stop.stderr.trim_end().to_owned())?;
    Ok(lines.lines().map(str::to_owned).collect())
}

/// `digest` runs the digest script at `script` with `words` in `children` and returns the digest
/// it prints, 64 lowercase hexadecimal digits.
fn digest(script: &Path, words: &[&OsStr], children: &Environ) -> Result<String, String> {
    let started = spawned(children, "bash", |bash| {
        bash.arg(script).args(words).stdin(Stdio::null());
        bash.stdout(Stdio::piped()).stderr(Stdio::piped());
        Ok(())
    });
    let ran = started
        .and_then(|bash| bash.wait_with_output())
        .map_err(|error| format!("{}: {:?}", script.display(), error.kind()))?;
    let printed = String::from_utf8_lossy(&ran.stdout);
    let printed = printed.trim_end();
    if ran.status.success() && is_hex(printed) {
        return Ok(printed.to_owned());
    }
    let said = String::from_utf8_lossy(&ran.stderr);
    let last = said.lines().last().unwrap_or("it printed no digest");
    Err(format!("{}: {last}", script.display()))
}

/// `taken` holds the install that `children` names to `HEAD`'s rule for the records of the start
/// tree at `tree`, and states the install's raw header digest in each record the rule takes it
/// for. It returns one notice for each record it rewrote: `the scratch tree's record RECORD states
/// this install's raw header digest RAW in the place of DIGEST`.
///
/// # Errors
///
/// `no native install that HEAD's rule takes at DIR: REASON`, with `DIR` the metadata directory
/// and `REASON` the refusal of the reader of `pkg-config`'s answers, the digest script's last line,
/// the path and the error's kind for a record or the records' directory that cannot be read or
/// written, `RECORD is no regular file of one name in the start tree` for a record the rule
/// matches whose entry is a link or another entry than a regular file, or has a second name, which
/// the tool does not rewrite, or `no install record of the start tree holds its header digest
/// DIGEST`.
pub(super) fn taken(
    install: &Install<'_>,
    [top, tree]: [&Path; 2],
    children: &Environ,
) -> Result<Vec<String>, String> {
    let directory = get(children, METADATA.0).cloned();
    let directory = directory.unwrap_or_else(|| METADATA.1.into());
    let read = || -> Result<Vec<String>, String> {
        let flags = answered(
            &directory,
            &["--cflags", "libdpdk", "spdk_nvme", "spdk_env_dpdk"],
        )?;
        let includedir = answered(&directory, &["--variable=includedir", "libdpdk"])?.concat();
        let prefix = answered(&directory, &["--variable=prefix", "libdpdk"])?.concat();
        let raw: Vec<&OsStr> = [&includedir]
            .into_iter()
            .chain(&flags)
            .map(OsStr::new)
            .collect();
        let records = tree.join(install.records);
        let unread =
            |path: &Path, error: &std::io::Error| format!("{}: {:?}", path.display(), error.kind());
        let listed = fs::read_dir(&records).map_err(|error| unread(&records, &error))?;
        let mut names: Vec<OsString> = listed.flatten().map(|entry| entry.file_name()).collect();
        names.sort();
        let (mut ruled, mut notices) = (Vec::<(Option<String>, String)>::new(), Vec::new());
        let mut rewritten = None;
        for name in &names {
            let path = records.join(name);
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let stated = text.lines().find_map(|line| line.strip_prefix(STATED));
            let target = text.lines().find(|line| line.starts_with(TARGET));
            let (Some(line), Some(stated)) = (target, stated) else {
                continue;
            };
            let record = record_prefix(includedir.as_bytes(), prefix.as_bytes(), line.as_bytes());
            let record = record.and_then(|record| std::str::from_utf8(record).ok());
            let record = record.map(str::to_owned);
            let known = ruled.iter().find(|(prefix, _)| *prefix == record);
            let by_rule = match known {
                Some((_, digest)) => digest.clone(),
                None => {
                    let mut words: Vec<&OsStr> = Vec::new();
                    if let Some(record) = &record {
                        words.extend(["--prefixes", &prefix, record].map(OsStr::new));
                    }
                    words.extend(&raw);
                    let taken = digest(&top.join(install.script), &words, children)?;
                    ruled.push((record, taken.clone()));
                    taken
                }
            };
            if by_rule != stated {
                continue;
            }
            let own = match &rewritten {
                Some(own) => own,
                None => rewritten.insert(digest(&tree.join(install.script), &raw, children)?),
            };
            if own != stated {
                // The rewrite goes by the record's name, so the entry is held to the rule the lay
                // holds a file it rewrites to: a regular file with one name, read with no link
                // followed. It says what stood there at this read.
                let entry = fs::symlink_metadata(&path).map_err(|error| unread(&path, &error))?;
                if !entry.file_type().is_file() || entry.nlink() != 1 {
                    return Err(format!(
                        "{}/{} is no regular file of one name in the start tree",
                        install.records,
                        Path::new(name).display()
                    ));
                }
                let (from, to) = (format!("{STATED}{stated}"), format!("{STATED}{own}"));
                fs::write(&path, text.replacen(&from, &to, 1))
                    .map_err(|error| unread(&path, &error))?;
                notices.push(format!(
                    "the scratch tree's record {}/{} states this install's raw header digest \
                     {own} in the place of {stated}",
                    install.records,
                    Path::new(name).display()
                ));
            }
        }
        if rewritten.is_none() {
            let digests: Vec<&str> = ruled.iter().map(|(_, digest)| digest.as_str()).collect();
            return Err(format!(
                "no install record of the start tree holds its header digest {}",
                digests.join(" or ")
            ));
        }
        Ok(notices)
    };
    read().map_err(|reason| {
        format!(
            "no native install that HEAD's rule takes at {}: {reason}",
            Path::new(&directory).display()
        )
    })
}
