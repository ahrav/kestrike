//! The native install a row's build asks for. The build script of a start tree compares the raw
//! digest of the install's headers with the install record it selects, where `HEAD`'s takes the
//! digest with the install's prefix replaced by the record's, so an install that `HEAD` builds on
//! can be one a start tree refuses. [`taken`] applies `HEAD`'s header-digest rule to the records
//! of the start tree and, for a record the rule matches, states the raw digest in the scratch
//! start tree's record, so the start tree's script passes its digest comparison for such an
//! install, and for no other, and keeps each other check of its own. It takes the digest by the
//! rule a second time behind the raw one and writes no record ahead of that: an install replaced
//! between the two takes would otherwise get a record of headers that `HEAD`'s rule never took,
//! which the start tree's script then compares with itself. That is the one rule of
//! `HEAD`'s that the tool applies: it runs nothing more of `HEAD`'s selection of an install, and
//! it compares nothing with `HEAD`'s own records.
//!
//! The tool selects no record itself. It takes the digest by `HEAD`'s rule against each record of
//! the start tree, with the words `native-install answer` gives for the install and the prefix that
//! `record_prefix` of the tool `native-install` reads from the record's target line, and a record
//! whose stated digest is that digest is one `HEAD`'s rule takes the install for. The start tree's
//! script then selects its record by its own rule.
//!
//! The word `native-install answer` is started as a child, of the tool's own image, in the
//! environment every other child of a row starts in. The reader inside that word starts
//! `pkg-config` with the environment it stands in, so a reader inside the tool's own process
//! would hand `pkg-config` each variable of the tool's caller, which the build never sees, and an
//! install the build can use could be refused for one of them.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;

use super::check::{Run, ended};
use super::table::Install;
use crate::environ::{Environ, get};
use crate::git::spawned;
use crate::measure::sha256::is_hex;
use crate::process::{Interrupt, exit_code};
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
/// `native-install`, which is the build script's. The run's image answers as the word
/// `native-install answer`, started in `children` and waited for under the run's record of
/// signals ([`ended`]): each line of its standard output is one word.
///
/// # Errors
///
/// For a word that does not exit 0, the last line of its standard error with one opening
/// `native-install: ` taken off, which is the reader's refusal; `native-install answer exited N`
/// or `native-install answer died with signal N` for one that wrote no such line;
/// `native-install answer did not start: KIND`; and `native-install answer was not read: KIND`
/// for a wait that failed or that a recorded signal ended.
fn answered(
    run: &Run<'_>,
    children: &Environ,
    directory: &OsStr,
    query: &[&str],
) -> Result<Vec<String>, String> {
    let word = format!("{} answer", native_install::NAME);
    let started = spawned(children, run.image, |tool| {
        tool.arg(run.top).args([native_install::NAME, "answer"]);
        tool.arg(directory).args(query).stdin(Stdio::null());
        tool.stdout(Stdio::piped()).stderr(Stdio::piped());
        Ok(())
    });
    let tool = started.map_err(|error| format!("{word} did not start: {:?}", error.kind()))?;
    let ran = ended(tool, run.interrupt)
        .map_err(|error| format!("{word} was not read: {:?}", error.kind()))?;
    if ran.status.success() {
        let words = String::from_utf8_lossy(&ran.stdout);
        return Ok(words.lines().map(str::to_owned).collect());
    }
    let said = String::from_utf8_lossy(&ran.stderr);
    let named = format!("{}: ", native_install::NAME);
    Err(match (said.lines().last(), exit_code(ran.status)) {
        (Some(line), _) => line.strip_prefix(&named).unwrap_or(line).to_owned(),
        (None, code) if code < 0 => format!("{word} died with signal {}", code.unsigned_abs()),
        (None, code) => format!("{word} exited {code}"),
    })
}

/// `digest` runs the digest script at `script` with `words` in `children` and returns the digest
/// it prints, 64 lowercase hexadecimal digits. It waits for the script under the tool's record of
/// signals, `interrupt` ([`ended`]).
fn digest(
    script: &Path,
    words: &[&OsStr],
    children: &Environ,
    interrupt: &Interrupt,
) -> Result<String, String> {
    let started = spawned(children, "bash", |bash| {
        bash.arg(script).args(words).stdin(Stdio::null());
        bash.stdout(Stdio::piped()).stderr(Stdio::piped());
        Ok(())
    });
    let ran = started
        .and_then(|bash| ended(bash, interrupt))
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
/// for. It reads the three answers of `pkg-config` for the install, each through a start of
/// `run`'s image in `children` ([`answered`]), and hands them to [`stated`],
/// whose notices it returns. Each child it starts is waited for under the run's record of
/// signals.
///
/// # Errors
///
/// `no native install that HEAD's rule takes at DIR: REASON`, with `DIR` the metadata directory
/// and `REASON` the refusal of the reader of `pkg-config`'s answers or a refusal of [`stated`].
pub(super) fn taken(
    run: &Run<'_>,
    install: &Install<'_>,
    tree: &Path,
    children: &Environ,
) -> Result<Vec<String>, String> {
    let directory = get(children, METADATA.0).cloned();
    let directory = directory.unwrap_or_else(|| METADATA.1.into());
    let asked = |query: &[&str]| answered(run, children, &directory, query);
    let read = || -> Result<Vec<String>, String> {
        let flags = asked(&["--cflags", "libdpdk", "spdk_nvme", "spdk_env_dpdk"])?;
        let includedir = asked(&["--variable=includedir", "libdpdk"])?.concat();
        let prefix = asked(&["--variable=prefix", "libdpdk"])?.concat();
        let answers = Answers {
            flags: &flags,
            includedir: &includedir,
            prefix: &prefix,
        };
        stated(install, [run.top, tree], children, &answers, run.interrupt)
    };
    read().map_err(|reason| {
        format!(
            "no native install that HEAD's rule takes at {}: {reason}",
            Path::new(&directory).display()
        )
    })
}

/// What `pkg-config` answered for an install: the words of its compiler flags, its include root
/// and the `prefix` variable of its libdpdk metadata.
pub(super) struct Answers<'a> {
    pub(super) flags: &'a [String],
    pub(super) includedir: &'a str,
    pub(super) prefix: &'a str,
}

/// `stated` is the part of [`taken`] behind `pkg-config`'s answers. It takes the header digest by
/// `HEAD`'s rule once for each record prefix among the records of the start tree at `tree`, in the
/// order of the records' names, and a record whose stated digest is that take is matched. It then
/// takes the raw digest by the start tree's script, and then the digest by the rule once more for
/// each prefix that matched a record, in the order of the first takes. Only behind that second
/// take does it write: each matched record whose stated digest is not the raw one gets the raw
/// one, with the notice `the scratch tree's record RECORD states this install's raw header digest
/// RAW in the place of DIGEST`. An install that is replaced and put back between the two takes
/// is not seen. Each digest script is waited for under the tool's record of signals, `interrupt`,
/// and behind a recorded signal no further one starts.
///
/// # Errors
///
/// The digest script's last line; the path and the error's kind for a record or the records'
/// directory that cannot be read or written, and for a digest script that does not start or
/// that a recorded signal ended; `no install record of the start tree holds its
/// header digest DIGEST` where no record is matched, with no raw digest taken; `the install's
/// header digest by HEAD's rule read A and then B, so the install changed while the tool read it`
/// for two takes that differ, with no record written; and `RECORD is no regular file of one name
/// in the start tree` for a matched record whose entry is a link or another entry than a regular
/// file, or has a second name, which the tool does not rewrite.
pub(super) fn stated(
    install: &Install<'_>,
    [top, tree]: [&Path; 2],
    children: &Environ,
    answers: &Answers<'_>,
    interrupt: &Interrupt,
) -> Result<Vec<String>, String> {
    let Answers {
        flags,
        includedir,
        prefix,
    } = *answers;
    let raw: Vec<&OsStr> = [includedir]
        .into_iter()
        .chain(flags.iter().map(String::as_str))
        .map(OsStr::new)
        .collect();
    let records = tree.join(install.records);
    let unread =
        |path: &Path, error: &std::io::Error| format!("{}: {:?}", path.display(), error.kind());
    let listed = fs::read_dir(&records).map_err(|error| unread(&records, &error))?;
    let mut names: Vec<OsString> = listed.flatten().map(|entry| entry.file_name()).collect();
    names.sort();
    let by_rule = |record: &Option<String>| {
        let mut words: Vec<&OsStr> = Vec::new();
        if let Some(record) = record {
            words.extend(["--prefixes", prefix, record].map(OsStr::new));
        }
        words.extend(&raw);
        digest(&top.join(install.script), &words, children, interrupt)
    };
    // The first takes, each with its record prefix, and the matched records: a record's name, its
    // text and the place of its prefix's take.
    let mut ruled = Vec::<(Option<String>, String)>::new();
    let mut matched = Vec::<(&OsString, String, usize)>::new();
    for name in &names {
        let Ok(text) = fs::read_to_string(records.join(name)) else {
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
        let at = match ruled.iter().position(|(prefix, _)| *prefix == record) {
            Some(at) => at,
            None => {
                let taken = by_rule(&record)?;
                ruled.push((record, taken));
                ruled.len() - 1
            }
        };
        if ruled[at].1 == stated {
            matched.push((name, text, at));
        }
    }
    if matched.is_empty() {
        let digests: Vec<&str> = ruled.iter().map(|(_, digest)| digest.as_str()).collect();
        return Err(format!(
            "no install record of the start tree holds its header digest {}",
            digests.join(" or ")
        ));
    }
    let own = digest(&tree.join(install.script), &raw, children, interrupt)?;
    let mut again: Vec<usize> = matched.iter().map(|(_, _, at)| *at).collect();
    again.sort_unstable();
    again.dedup();
    for at in again {
        let (record, first) = &ruled[at];
        let second = by_rule(record)?;
        if second != *first {
            return Err(format!(
                "the install's header digest by HEAD's rule read {first} and then {second}, so \
                 the install changed while the tool read it"
            ));
        }
    }
    let mut notices = Vec::new();
    for (name, text, at) in &matched {
        // A matched record states the first take of its prefix.
        let stated = &ruled[*at].1;
        if own == *stated {
            continue;
        }
        // The rewrite goes by the record's name, so the entry is held to the rule the lay holds
        // a file it rewrites to: a regular file with one name, read with no link followed. It
        // says what stood there at this read.
        let path = records.join(name);
        let entry = fs::symlink_metadata(&path).map_err(|error| unread(&path, &error))?;
        if !entry.file_type().is_file() || entry.nlink() != 1 {
            return Err(format!(
                "{}/{} is no regular file of one name in the start tree",
                install.records,
                Path::new(name).display()
            ));
        }
        let (from, to) = (format!("{STATED}{stated}"), format!("{STATED}{own}"));
        fs::write(&path, text.replacen(&from, &to, 1)).map_err(|error| unread(&path, &error))?;
        notices.push(format!(
            "the scratch tree's record {}/{} states this install's raw header digest {own} in \
             the place of {stated}",
            install.records,
            Path::new(name).display()
        ));
    }
    Ok(notices)
}
