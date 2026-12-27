//! Outcome records give the run judge each libtest program's outcomes from the program's own log.
//!
//! A record is a file `<program>.<digits>.outcomes` in the records' directory. `<program>` is the file
//! name of a test executable, as the run's `Running` header writes it. The file holds the lines that
//! libtest writes to its `--logfile`, one for each case that ended: `ok NAME`, `failed NAME`,
//! `failed: MESSAGE NAME`, `ignored NAME` or `ignored: REASON NAME`. Libtest writes those lines
//! through a descriptor of its own. A test case and its child processes write to the program's
//! standard streams, which the run's text holds.
//!
//! [`recorded`] checks for a one-to-one match between the programs that `Running` headers name and
//! the records. The names of a `doc:` target and of a target that runs its own harness come from the
//! text's lines.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use super::input::Inputs;
use super::judges::list_of;
use super::summaries::{
    EXECUTION_MISMATCH, Error, Refusal, Summary, TOOL_FAILURE, executable_of, quoted, target_of,
};
use crate::text::{Text, text};

const RECORD: &str = ".outcomes";

fn mismatch(reason: Text) -> Error {
    Error::Refused(Refusal::new(EXECUTION_MISMATCH, reason))
}

/// `programs` returns the target and the executable's file name of each `Running` header of `run`,
/// in the text's order.
fn programs(run: &Text) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in run.splitlines() {
        let stripped = line.strip();
        let Some(stripped) = stripped.to_str() else {
            continue;
        };
        if let (Some(target), Some(path)) = (target_of(stripped), executable_of(stripped)) {
            let name = path.rsplit('/').next().unwrap_or(path);
            found.push((target, name.to_owned()));
        }
    }
    found
}

/// `records` returns the program and the file name of each entry of `directory` whose name ends in
/// `.outcomes`, sorted.
fn records(directory: &Path) -> Result<Vec<(String, String)>, Error> {
    let unreadable = |error: io::Error| {
        let reason = text!("unreadable input ", directory, ": ", error.to_string());
        Error::Refused(Refusal::new(TOOL_FAILURE, reason))
    };
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).map_err(unreadable)? {
        let name = entry.map_err(unreadable)?.file_name();
        if !name.as_encoded_bytes().ends_with(RECORD.as_bytes()) {
            continue;
        }
        let program = name
            .to_str()
            .and_then(|name| name.strip_suffix(RECORD))
            .and_then(|stem| stem.rsplit_once('.'))
            .filter(|(program, start)| {
                !program.is_empty()
                    && !start.is_empty()
                    && start.bytes().all(|byte| byte.is_ascii_digit())
            });
        let Some((program, _)) = program else {
            let found = text!("the entry ", Text::from_os(&name).repr(), " of ", directory);
            return Err(mismatch(text!(found, " has no record's name")));
        };
        let name = name.to_str().expect("the name gave a program");
        found.push((program.to_owned(), name.to_owned()));
    }
    found.sort();
    Ok(found)
}

pub fn record_names(directory: &Path) -> Result<Vec<String>, Error> {
    Ok(records(directory)?
        .into_iter()
        .map(|(_, name)| name)
        .collect())
}

/// `outcomes` returns the `ok`, `failed` and `ignored` names of the record `file`, whose text is
/// `record`, each list in the record's order.
fn outcomes(file: &str, record: &Text) -> Result<[Vec<String>; 3], Error> {
    let refuse = |words: Text| mismatch(text!("the record ", file, " ", words));
    let mut names: [Vec<String>; 3] = Default::default();
    let text = record
        .to_str()
        .ok_or_else(|| refuse(Text::from("holds a lone surrogate")))?;
    if text.is_empty() {
        return Ok(names);
    }
    let Some(lines) = text.strip_suffix('\n') else {
        return Err(refuse(Text::from("ends without a line feed")));
    };
    let mut seen = HashSet::new();
    for line in lines.split('\n') {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let name = rest.rsplit(' ').next().unwrap_or_default();
        let at = match word {
            "ok" if name == rest => 0,
            "failed" if name == rest => 1,
            "failed:" if name != rest => 1,
            "ignored" if name == rest => 2,
            "ignored:" if name != rest => 2,
            _ => names.len(),
        };
        if at == names.len() || name.is_empty() {
            let line = quoted(&Text::from(line));
            return Err(refuse(text!("holds a line that is no outcome: ", line)));
        }
        if !seen.insert(name) {
            return Err(refuse(text!("holds the outcome of ", name, " twice")));
        }
        names[at].push(name.to_owned());
    }
    Ok(names)
}

/// `recorded` reads the record of each program that a `Running` header of `run` names, in `directory`
/// and through `inputs`, and passes the record's names to the target's summary with
/// [`Summary::take_record`]. It skips each target that `own_harness` selects. The result lists each
/// target that took a record with the count [`Summary::take_record`] returned.
///
/// # Errors
///
/// [`Error::Refused`] with [`TOOL_FAILURE`] where listing `directory` or reading a record fails, and with
/// [`EXECUTION_MISMATCH`] for an `.outcomes` name outside the form `<program>.<digits>.outcomes`, for a
/// record whose program the kept headers lack, for two programs of one target, for a kept header's program
/// with zero or several records, for a failed outcome of a target that has no summary, and for a record with
/// a lone surrogate, an unterminated last line, a line outside the five forms or one name on two lines.
pub fn recorded(
    run: &Text,
    summaries: &mut [(String, Summary)],
    own_harness: &dyn Fn(&str) -> bool,
    directory: &Path,
    inputs: &Inputs<'_>,
) -> Result<Vec<(String, usize)>, Error> {
    let mut programs = programs(run);
    programs.retain(|(target, _)| !own_harness(target));
    let records = records(directory)?;
    for (program, file) in &records {
        if !programs.iter().any(|(_, started)| started == program) {
            let found = text!(
                "the record ",
                file,
                " in ",
                directory,
                " names the program "
            );
            let words = ", which no `Running` line of the run starts with libtest's harness";
            return Err(mismatch(text!(found, program, words)));
        }
    }
    let mut unread = Vec::new();
    for (at, (target, program)) in programs.iter().enumerate() {
        let mut earlier = programs[..at].iter();
        if let Some((_, first)) = earlier.find(|(of, started)| of == target && started != program) {
            let both = text!(target, ": the programs ", first, " and ", program);
            return Err(mismatch(text!(both, " are both started for one target")));
        }
        let mut files = records.iter().filter(|(of, _)| of == program);
        let (Some((_, file)), None) = (files.next(), files.next()) else {
            let files: Vec<&str> = records
                .iter()
                .filter(|(of, _)| of == program)
                .map(|(_, file)| file.as_str())
                .collect();
            let found = match files.len() {
                0 => "no record".to_owned(),
                count => format!("{count} records, {}", files.join(" and ")),
            };
            let named = text!(target, ": the program ", program, " has ", found);
            return Err(mismatch(text!(named, " in ", directory)));
        };
        let names = outcomes(file, &*inputs(&directory.join(file))?)?;
        match summaries.iter_mut().find(|(name, _)| name == target) {
            Some((_, summary)) => unread.push((target.clone(), summary.take_record(names))),
            None if names[1].is_empty() => {}
            None => {
                let failed = list_of(names[1].iter().map(String::as_str));
                let found = text!(target, " reports failed outcomes ", failed);
                return Err(mismatch(text!(found, " and produced no summary")));
            }
        }
    }
    Ok(unread)
}

#[cfg(test)]
#[path = "outcomes_tests.rs"]
mod tests;
