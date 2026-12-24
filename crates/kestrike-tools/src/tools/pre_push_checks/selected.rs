//! Failure lines name the changed paths that selected a refused row of Rust cases.
//!
//! The plan stores each tip's selected rows. [`clause`] reconstructs a row's selecting paths: for
//! each pair in [`Plan::scans`] matching `tip` and the optional `base`, it runs the plan's
//! `git diff` and keeps each path for which [`checks_for`] holds the row given that path alone.
//! [`selecting`] passes empty members to [`checks_for`] and an empty frozen list to
//! [`validator_change`]. When the read succeeds with an empty path list, [`worded`] returns
//! [`UNNAMED`] for `Check::Judges` if any scan matches `tip`; otherwise it returns [`UNBASED`].

use std::collections::HashSet;
use std::ffi::OsString;

use crate::git;
use crate::hook::{Check, Failure, Held, Members, Plan, argument, checks_for, validator_change};
use crate::text::Text;

use super::cancel;

const UNBASED: &str = "selected with no comparison base";

const UNNAMED: &str =
    "selected by an input of the chaos contract or a remote commit this clone lacks";

pub(super) fn listed(items: &[String], most: usize) -> String {
    let (named, rest) = items.split_at(items.len().min(most));
    let named = named.join(", ");
    if rest.is_empty() {
        named
    } else {
        format!("{named} and {} more", rest.len())
    }
}

pub(super) fn plain(text: &str) -> String {
    let read = Text::from(text);
    if read.is_printable() {
        text.to_owned()
    } else {
        read.repr()
    }
}

/// `Some(base)` limits the read to the pair of `tip` with that base, and `None` reads every
/// pair of `tip`.
pub(super) fn clause(plan: &Plan, tip: &Text, check: Check, base: Option<&Text>) -> String {
    let bases: Vec<&Text> = plan
        .scans()
        .iter()
        .filter(|(_, head)| head == tip)
        .map(|(from, _)| from)
        .collect();
    let compared = bases
        .iter()
        .copied()
        .filter(|from| base.is_none_or(|base| base == *from));
    worded(
        selecting(plan, tip, check, compared),
        check == Check::Judges && !bases.is_empty(),
    )
}

fn worded(read: Result<Vec<String>, Failure>, compared: bool) -> String {
    match read {
        Err(error) => format!("its selecting path was not read: {error}"),
        Ok(paths) if !paths.is_empty() => format!("selected by {}", listed(&paths, 1)),
        Ok(_) if compared => UNNAMED.to_owned(),
        Ok(_) => UNBASED.to_owned(),
    }
}

fn selecting<'a>(
    plan: &Plan,
    tip: &Text,
    check: Check,
    bases: impl Iterator<Item = &'a Text>,
) -> Result<Vec<String>, Failure> {
    let environ = plan.environ();
    let holds_marker = match check.row().held {
        Some(marker) if check != Check::LinksSelfTest => {
            let args = [
                OsString::from("ls-tree"),
                "-z".into(),
                "--full-tree".into(),
                argument(tip),
                "--".into(),
                format!(":(literal){marker}").into(),
            ];
            cancel::check().map_err(Failure::Cancelled)?;
            git::git(environ, &args)?
                .split_terminator('\0')
                .filter_map(|record| record.split_once('\t'))
                .any(|(entry, path)| path == marker && !entry.starts_with("160000 "))
        }
        _ => false,
    };
    let held = Held {
        contract: false,
        select_tests: false,
        admit: false,
        replay: false,
        judges: holds_marker,
        gameday: holds_marker,
        host_stop: holds_marker,
        suite: holds_marker,
        tla_check: holds_marker,
        cell_starts: holds_marker,
    };
    let none = Members::default();
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for base in bases {
        cancel::check().map_err(Failure::Cancelled)?;
        let args = [
            OsString::from("diff"),
            "--no-renames".into(),
            "--no-relative".into(),
            "--ignore-submodules=none".into(),
            "--name-only".into(),
            "-z".into(),
            argument(base),
            argument(tip),
        ];
        for path in git::git(environ, &args)?.split_terminator('\0') {
            let one = [path];
            let validator = validator_change(&one, &[])?;
            let rows = checks_for(&one, Some(&none), Some(&none), false, validator, held);
            if rows.contains(&check) && seen.insert(path.to_owned()) {
                found.push(path.to_owned());
            }
        }
    }
    if let Some(first) = found.first_mut() {
        *first = plain(first);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_list_names_its_first_items_and_counts_the_others() {
        let three = paths(&["a", "b", "c"]);
        assert_eq!(listed(&three, 1), "a and 2 more");
        assert_eq!(listed(&three, 2), "a, b and 1 more");
        assert_eq!(listed(&three, 3), "a, b, c");
        assert_eq!(listed(&three, 4), "a, b, c");
        assert_eq!(listed(&[], 1), "");
    }

    #[test]
    fn a_clause_names_the_first_path_or_why_no_path_selects_the_row() {
        let found = |names: &[&str]| Ok(paths(names));
        assert_eq!(
            worded(found(&["tla/Lifecycle.cfg"]), false),
            "selected by tla/Lifecycle.cfg"
        );
        assert_eq!(
            worded(found(&["tla/Device.cfg", "tla/Device.tla", "x"]), true),
            "selected by tla/Device.cfg and 2 more"
        );
        assert_eq!(
            worded(found(&[]), false),
            "selected with no comparison base"
        );
        assert_eq!(
            worded(found(&[]), true),
            "selected by an input of the chaos contract or a remote commit this clone lacks"
        );
        assert_eq!(
            worded(Err(Failure::Form("git diff: cut short".into())), true),
            "its selecting path was not read: git diff: cut short"
        );
        assert_eq!(plain("a\u{1b}[2Jb"), "'a\\x1b[2Jb'");
        assert_eq!(plain("tla/Lifecycle.cfg"), "tla/Lifecycle.cfg");
    }
}
