use std::ffi::OsStr;
use std::fs::File;
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::contract::{LISTED_TWICE, bound_blob, git_read};
use super::evidence::read_open;
use super::fault::Fault;
use super::report::Refusal;
use super::shared::{Crash, READ_LIMIT, spelled};
use crate::environ::Environ;
use crate::git;
use crate::json::Value;
use crate::research_artifacts::tree_entries;
use crate::text::text;

pub(super) const SOURCE: &str = "crates/kestrike/src/failover/rollout_tests/landed.rs";
const CODE: &str = "landed-table";
pub(super) const UNHELD: &str = "verify-receipts: the merge base holds no written format table, so the landed copy is compared with none";

type Row = (String, [String; 4]);

fn number(text: &str) -> Option<(&str, &str)> {
    const MAX: &str = "u32::MAX";
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    match (text.strip_prefix(MAX), digits) {
        (Some(rest), _) => Some((MAX, rest)),
        (None, 0) => None,
        (None, digits) => Some(text.split_at(digits)),
    }
}

fn row(text: &str) -> Option<(Row, &str)> {
    let (name, rest) = text.strip_prefix("(\"")?.split_once("\",(")?;
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let (read_low, rest) = number(rest)?;
    let (read_high, rest) = number(rest.strip_prefix(',')?)?;
    let (write_low, rest) = number(rest.strip_prefix("),(")?)?;
    let (write_high, rest) = number(rest.strip_prefix(',')?)?;
    let rest = rest.strip_prefix("))")?;
    let values = [read_low, read_high, write_low, write_high].map(str::to_owned);
    Some(((name.to_owned(), values), rest))
}

pub(super) fn table(source: &str, name: &str) -> Result<Option<Vec<Row>>, String> {
    let opener = format!("const {name}: &[Row] = &[");
    let mut found = source.match_indices(&opener);
    let Some((at, _)) = found.next() else {
        return Ok(None);
    };
    if found.next().is_some() {
        return Err(format!("it holds the table {name} twice"));
    }
    let body = &source[at + opener.len()..];
    let (body, _) = body
        .split_once("];")
        .ok_or_else(|| format!("its table {name} has no end"))?;
    let packed: String = body.chars().filter(|each| !each.is_whitespace()).collect();
    let (mut rows, mut rest) = (Vec::new(), packed.as_str());
    while !rest.is_empty() {
        let (read, behind) = row(rest).ok_or_else(|| {
            let shown: String = rest.chars().take(40).collect();
            format!("its table {name} holds no row at `{shown}`")
        })?;
        rows.push(read);
        rest = match behind.strip_prefix(',') {
            Some(behind) => behind,
            None if behind.is_empty() => behind,
            None => {
                return Err(format!(
                    "its table {name} holds two rows with no comma between"
                ));
            }
        };
    }
    rows.sort();
    Ok(Some(rows))
}

fn shown((name, [read_low, read_high, write_low, write_high]): &Row) -> String {
    format!("(\"{name}\", ({read_low}, {read_high}), ({write_low}, {write_high}))")
}

fn refusal(reason: String) -> Refusal {
    Refusal {
        code: CODE,
        record: Value::Null,
        reason: text!(SOURCE, ": ", reason),
    }
}

pub(super) fn landed_judgment(
    base: Option<&str>,
    tree: &str,
) -> (Vec<Refusal>, Option<&'static str>) {
    let held = |source: &str, name: &str, side: &str| match table(source, name) {
        Ok(Some(rows)) => Ok(rows),
        Ok(None) => Err(format!("{side} holds no table {name}")),
        Err(reason) => Err(format!("{side}: {reason}")),
    };
    let tables = held(tree, "TABLE", "the tree").and_then(|table| {
        let landed = held(tree, "LANDED", "the tree")?;
        Ok((table, landed))
    });
    let (built, landed) = match tables {
        Ok(tables) => tables,
        Err(reason) => return (vec![refusal(reason)], None),
    };
    let Some(base) = base else {
        return (Vec::new(), Some(UNHELD));
    };
    let parent = match table(base, "TABLE") {
        Ok(Some(parent)) => parent,
        Ok(None) => return (Vec::new(), Some(UNHELD)),
        Err(reason) => return (vec![refusal(format!("the merge base: {reason}"))], None),
    };
    if parent == built || parent == landed {
        return (Vec::new(), None);
    }
    let lacks = parent.iter().filter(|row| !landed.contains(row));
    let extra = landed.iter().filter(|row| !parent.contains(row));
    let differences: Vec<String> = lacks
        .map(|row| format!("LANDED lacks {}", shown(row)))
        .chain(extra.map(|row| format!("LANDED holds {}", shown(row))))
        .collect();
    let reason = format!(
        "TABLE differs from the merge base's, so LANDED holds the merge base's TABLE row for row: {}",
        differences.join("; ")
    );
    (vec![refusal(reason)], None)
}

fn tree_source(top: &Path) -> Result<Option<String>, Fault> {
    let path = spelled(&top.join(SOURCE));
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Fault::system(&path, &error)),
    };
    let bytes = read_open(file, &path, READ_LIMIT)?;
    let text = String::from_utf8(bytes)
        .map_err(|error| Fault::new("UnicodeDecodeError", error.to_string()))?;
    Ok(Some(text))
}

fn base_source(top: &Path, environ: &Environ, commit: &str) -> Result<Option<String>, Fault> {
    let environ = &git::without_pathspec_modes(environ.clone());
    let unreadable =
        |reason: &str| Crash::new(text!("unreadable ", SOURCE, " at ", commit, reason));
    let listing = ["ls-tree", "-z", "-l", "--full-tree", commit, "--", SOURCE].map(OsStr::new);
    let listed = git_read(top, environ, &listing)?
        .ok_or_else(|| Crash::new(text!("unreadable tree of ", commit)))?;
    let entries = tree_entries(&listed);
    let mut found = entries
        .iter()
        .filter(|entry| entry.path == SOURCE.as_bytes());
    let Some(entry) = found.next() else {
        return Ok(None);
    };
    if found.next().is_some() {
        return Err(unreadable(&format!(": {LISTED_TWICE}")).into());
    }
    let bytes = bound_blob(top, environ, commit, SOURCE, entry)?;
    let text = String::from_utf8(bytes).map_err(|_| unreadable(": it is no UTF-8 text"))?;
    Ok(Some(text))
}

pub(super) fn landed_command(
    top: &Path,
    environ: &Environ,
    base: Option<&str>,
) -> Result<(Vec<Refusal>, Option<&'static str>), Fault> {
    let (Some(commit), Some(tree)) = (base, tree_source(top)?) else {
        return Ok((Vec::new(), None));
    };
    let base = base_source(top, environ, commit)?;
    Ok(landed_judgment(base.as_deref(), &tree))
}
