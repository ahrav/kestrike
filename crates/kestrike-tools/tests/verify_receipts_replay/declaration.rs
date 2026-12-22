//! The admission's one parse of the Quint declaration, at the command line: the catalog's
//! lookup of the names a Quint record may cite and the check of the declaration's `blocked`
//! mapping judge one version of the file. Each case builds
//! the pointer cases' fixture, whose catalog holds one Quint record, with the case's text as
//! the Quint declaration, commits it as a repository's one commit under the name `origin/main` and
//! runs the built tool's `admit --base origin/main` on it. The catalog's lookup of the names
//! that record may cite reads the declaration ahead of the admission's first question to Git,
//! which asks for the base, and the check of the declaration's `blocked` mapping stands behind
//! that question. A stand-in for Git, first on the tool's search path, therefore changes the
//! file between those two uses at its first call, and hands every question on to Git. The
//! pointer rule reads the same file on its own where a ledger's entry asks it to; the fixture's
//! ledgers hold no such entry, so no case here runs that read.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::json::{self, Value};
use super::pointer::{self, EXPECTED};
use super::runner::{Seam, committed};
use super::{CRASH, CommandLine, NOTICE};

/// A case that the fixture's Quint record cites and the checkout's declaration lists.
const CITED: &str = "binder-reach-guarded-unlink";

/// The lane's fault for a `blocked` mapping that holds an empty gate or names a case the
/// declaration does not list.
pub(super) const EMPTY_GATE: &str = "the blocked mapping names an undeclared case or empty gate";

/// What the stand-in for Git does to the declaration at its first call.
enum Between<'a> {
    /// Puts this text in the declaration's place.
    Replaced(&'a str),
    /// Takes the declaration out of the checkout.
    Removed,
}

/// `declaration` is the checkout's own Quint declaration, which the pointer cases' fixture
/// plants unchanged, on one line, with each value of `members` in the place of the member of
/// its name.
pub(super) fn declaration(members: &[(&str, &str)]) -> String {
    let text = fs::read_to_string(Path::new(pointer::REAL).join(EXPECTED));
    let text = text.expect("the checkout holds its Quint declaration");
    let Ok(Value::Object(mut declared)) = json::parse(&text) else {
        panic!("the Quint declaration is an object");
    };
    for (name, value) in members {
        declared.insert(*name, json::parse(value).expect("a member is JSON"));
    }
    json::line(&Value::Object(declared))
}

/// A declaration that the catalog's lookup passes and the check of its `blocked` mapping
/// refuses: it lists every case the fixture's record cites, and its `blocked` mapping holds an
/// empty gate, which the lane's validation refuses.
fn refused() -> String {
    declaration(&[("blocked", &format!(r#"{{"{CITED}": ""}}"#))])
}

/// `admitted` runs the admission over the fixture with `first` as its Quint declaration, under
/// a workflow whose `evidence-quint` upload lists the directory of the shard runs where
/// `listed` holds and the join's report in its place otherwise, and returns the run's exit
/// status with the lines of its standard error that are a crash or the `saved-join-only`
/// notice. With a change `between`, Git's stand-in
/// makes it at its first call, and the declaration's path is held to the change behind the
/// run, so a run that asked Git nothing fails the case.
fn admitted(first: &str, listed: bool, between: Option<Between<'_>>) -> (u8, Vec<String>) {
    let (scratch, _removed) = CommandLine.scratch();
    let (top, bin) = (scratch.join("checkout"), scratch.join("bin"));
    for directory in [&top, &bin] {
        fs::create_dir(directory).expect("a scratch directory is made");
    }
    pointer::fixture(&top);
    if !listed {
        super::unlisted(&top);
    }
    pointer::write(&top, EXPECTED, first);
    committed(&top).expect("the fixture is committed as the base");
    let (declared, aside) = (top.join(EXPECTED), scratch.join("aside.json"));
    let mut search = OsString::from("/usr/bin:/bin");
    if let Some(between) = &between {
        let (from, to) = match between {
            Between::Replaced(second) => {
                fs::write(&aside, second).expect("the second version is written");
                (&aside, &declared)
            }
            Between::Removed => (&declared, &aside),
        };
        let (from, to) = (from.display().to_string(), to.display().to_string());
        assert!(
            !from.contains('\'') && !to.contains('\''),
            "the shell text quotes each path whole"
        );
        let stand_in = format!(
            "#!/bin/sh\nif [ -e '{from}' ]; then mv '{from}' '{to}'; fi\nPATH=/usr/bin:/bin exec git \"$@\"\n"
        );
        crate::stand_in::executable(&bin.join("git"), &stand_in);
        search = bin.into_os_string();
        search.push(":/usr/bin:/bin");
    }
    let args = ["admit", "--base", "origin/main"].map(OsString::from);
    let (code, _, stderr) = CommandLine.run(&top, &args, &[("PATH".into(), search)]);
    let stands = fs::read_to_string(&declared).ok();
    match between {
        Some(Between::Replaced(second)) => {
            assert_eq!(stands.as_deref(), Some(second), "the file was replaced");
        }
        Some(Between::Removed) => assert_eq!(stands, None, "the file was removed"),
        None => assert_eq!(stands.as_deref(), Some(first), "the file stands"),
    }
    let stderr = String::from_utf8(stderr).expect("the notices are UTF-8");
    let said = stderr
        .lines()
        .filter(|line| line.starts_with(CRASH) || line.starts_with(NOTICE));
    (code, said.map(str::to_owned).collect())
}

/// The catalog's lookup and the check of the `blocked` mapping judge one version of the
/// declaration. The second version, put in the
/// first's place between the lookup and the check, holds a valid empty mapping and lists no
/// case: an admission that read the file once for each use would pass the lookup on the first
/// version and the check on the second, and end at exit 0. The run ends in the first
/// version's fault, whether or not the upload lists the directory of the shard runs.
#[test]
fn the_admission_judges_one_version_of_a_declaration_that_is_replaced_behind_its_lookup() {
    let second = declaration(&[("blocked", "{}"), ("tests", "[]")]);
    let replaced = |listed| admitted(&refused(), listed, Some(Between::Replaced(&second)));
    let fault = (2, vec![format!("{CRASH}{EMPTY_GATE}")]);
    assert_eq!([true, false].map(replaced), [fault.clone(), fault]);
}

/// The version that the lookup read is the one the check judges, also where that version is
/// the one the check passes. The first version here holds a valid empty mapping, and the
/// second, put in its place between the lookup and the check, the empty gate: an admission
/// that held the mapping it had read to the lane's validation and then opened the path again,
/// as for the records that no gate withholds, would end in the second version's fault, and one
/// that chose those records from a second read without that validation would find the
/// fixture's record withheld and print no notice. The run ends at exit 0 with no crash under
/// either upload: with no line where the upload lists the directory of the shard runs, and with
/// the `saved-join-only` notice of the one record, which the first version does not withhold,
/// where it does not.
#[test]
fn the_admission_passes_the_declaration_it_read_where_a_refused_one_replaces_it_behind_its_lookup()
{
    let first = declaration(&[("blocked", "{}")]);
    let replaced = |listed| admitted(&first, listed, Some(Between::Replaced(&refused())));
    assert_eq!(
        [true, false].map(replaced),
        [(0, Vec::new()), (0, vec![super::noticed()])]
    );
}

/// A declaration that the lookup read is judged as it stood, also where the file is gone by
/// the time of the check. Under an upload that lists the directory of the shard runs, an
/// admission that looked at the path again for the check would find no declaration there, hold
/// no mapping to the lane's validation and end at exit 0.
#[test]
fn the_admission_judges_the_declaration_it_read_where_the_file_is_removed_behind_its_lookup() {
    let ended = admitted(&refused(), true, Some(Between::Removed));
    assert_eq!(ended, (2, vec![format!("{CRASH}{EMPTY_GATE}")]));
}

/// The admission parses the declaration as the Quint judge does, which refuses an object that
/// repeats a member. The declaration here holds `blocked` twice at its top level, first as a
/// mapping with an empty gate and last as a valid empty mapping: a parse that kept the last
/// value would admit the checkout, and one that kept the first would end in the lane's fault
/// for the gate. The run ends in the crash of an unreadable declaration that names the member,
/// whether or not the upload lists the directory of the shard runs: the catalog's lookup is the
/// first use to ask for the file in both runs, and the crash is that one read's.
#[test]
fn the_admission_refuses_a_declaration_that_repeats_a_member_as_unreadable() {
    let last = declaration(&[("blocked", "{}")]);
    let repeated = format!(r#"{{"blocked": {{"{CITED}": ""}}, {}"#, &last[1..]);
    let ended = [true, false].map(|listed| admitted(&repeated, listed, None));
    let unreadable = |(code, crashes): &(u8, Vec<String>)| {
        let named = |crash: &String| {
            crash.starts_with(&format!("{CRASH}unreadable "))
                && crash.ends_with(&format!("/{EXPECTED}: repeated member blocked"))
        };
        *code == 2 && crashes.len() == 1 && crashes.iter().all(named)
    };
    assert!(ended.iter().all(unreadable), "{ended:?}");
}
