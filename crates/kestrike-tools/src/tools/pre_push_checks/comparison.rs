//! Evidence from one completed contract or chaos library check. Each arm writes to an unlinked
//! file in its worktree. The hook reads the same descriptor after the leader exits.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::hook::Check;
use crate::selector::{READ_BYTES, parse_summaries};
use crate::text::Text;

pub(super) fn capture(tree: &Path) -> io::Result<File> {
    let path = tree.join(".pre-push-output");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .create_new(true)
        .open(&path)?;
    fs::remove_file(path)?;
    Ok(file)
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Record {
    Finding {
        path: &'static str,
        row: String,
        rule: String,
        message: String,
    },
    Failed(String),
}

impl std::fmt::Display for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Finding {
                path,
                row,
                rule,
                message,
            } => write!(f, "{path}: {row}: {rule}: {message}"),
            Self::Failed(name) => f.write_str(name),
        }
    }
}

pub(super) fn records(
    check: Check,
    mut file: File,
    code: Option<i32>,
) -> Result<BTreeSet<Record>, String> {
    file.rewind().map_err(|e| e.to_string())?;
    let mut data = String::new();
    file.take(READ_BYTES + 1)
        .read_to_string(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > READ_BYTES {
        return Err("output exceeds the selector's byte limit".into());
    }
    match check {
        Check::Contract => findings(&data, code),
        Check::Judges => cases(&data, code),
        _ => unreachable!("only the two chaos rows compare outputs"),
    }
}

fn findings(data: &str, code: Option<i32>) -> Result<BTreeSet<Record>, String> {
    let mut found = BTreeSet::new();
    if data.is_empty() && code == Some(0) {
        return Ok(found);
    }
    if code != Some(1) || !data.ends_with('\n') {
        return Err(format!(
            "incomplete validator output or unexpected exit {code:?}"
        ));
    }
    for line in data.lines() {
        let mut fields = line.splitn(3, ": ");
        let (Some(row), Some(rule), Some(message)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err("expected row: rule: detail".into());
        };
        if row.is_empty()
            || rule.is_empty()
            || message.is_empty()
            || !rule
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("malformed validator finding".into());
        }
        let record = Record::Finding {
            path: "chaos/ledger.json",
            row: row.into(),
            rule: rule.into(),
            message: message.into(),
        };
        if !found.insert(record) {
            return Err("indistinguishable validator findings".into());
        }
    }
    Ok(found)
}

fn cases(data: &str, code: Option<i32>) -> Result<BTreeSet<Record>, String> {
    let summaries = parse_summaries(&Text::from(data)).map_err(|e| e.to_string())?;
    let [(_, summary)] = summaries.as_slice() else {
        return Err("expected one libtest target".into());
    };
    let mut seen = BTreeSet::new();
    for (names, count) in [
        (summary.ok(), summary.passed()),
        (summary.failed_names(), summary.failed()),
        (summary.ignored_names(), summary.ignored()),
    ] {
        if *count != names.len().into() || !names.iter().all(|name| seen.insert(name)) {
            return Err("case names disagree with the summary".into());
        }
    }
    let count = seen.len();
    let header = if count == 1 {
        "running 1 test".into()
    } else {
        format!("running {count} tests")
    };
    let expected = if summary.failed_names().is_empty() {
        0
    } else {
        101
    };
    if count == 0
        || summary.lines() != 1
        || code != Some(expected)
        || data.trim_start_matches('\n').lines().next() != Some(header.as_str())
        || !data.ends_with('\n')
        || data
            .lines()
            .skip_while(|line| *line != header)
            .skip(1)
            .take(count)
            .any(|line| !line.starts_with("test ") || !line.contains(" ... "))
        || !data
            .trim_end()
            .lines()
            .last()
            .is_some_and(|line| line.starts_with("test result: "))
    {
        return Err(format!(
            "incomplete case results or unexpected cargo exit {code:?}"
        ));
    }
    Ok(summary
        .failed_names()
        .iter()
        .cloned()
        .map(Record::Failed)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findings_keep_the_row_rule_and_complete_message_and_refuse_duplicates() {
        let data = "r1: rule: a: detail\nr2: rule: a: detail\nr1: other-rule: a: detail\nr1: rule: b: detail\n";
        let found = findings(data, Some(1)).unwrap();
        assert_eq!(found.len(), 4);
        assert!(found.contains(&Record::Finding {
            path: "chaos/ledger.json",
            row: "r1".into(),
            rule: "rule".into(),
            message: "a: detail".into()
        }));
        for bad in [
            "r: rule: m\nr: rule: m\n",
            "r: rule: m",
            "r: : m\n",
            ": rule: m\n",
        ] {
            assert!(findings(bad, Some(1)).is_err(), "{bad:?}");
        }
        assert!(findings(data, Some(0)).is_err());
        assert!(findings("", Some(1)).is_err());
    }

    #[test]
    fn case_results_require_unique_names_counts_and_an_exit_matching_the_summary() {
        let log = "running 2 tests\ntest a ... ok\ntest b ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        assert_eq!(
            cases(log, Some(101)).unwrap(),
            BTreeSet::from([Record::Failed("b".into())])
        );
        for bad in [
            log.replace("test b", "test a"),
            log.replace("1 passed", "2 passed"),
            log.replace("running 2", "running 3"),
            log.replace("test b ... FAILED\n", ""),
            log[..log.find("test result:").unwrap()].to_owned(),
        ] {
            assert!(cases(&bad, Some(101)).is_err(), "{bad:?}");
        }
        assert!(cases(log, Some(1)).is_err());
        assert!(cases("", Some(0)).is_err());
    }
}
