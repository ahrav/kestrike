//! The admission's read of the Quint declaration, at the command line: the catalog's lookup of
//! the names a Quint record may cite and the check of the declaration's `blocked` mapping judge
//! one parse of the file, and that read goes through no link below the checkout's top. Each
//! case builds the pointer
//! cases' fixture, whose catalog holds one Quint record, and runs the built tool's `admit` on
//! it.
//!
//! The cases of the one parse put the case's text in the declaration's place, commit the
//! fixture as a repository's one commit under the name `origin/main` and run
//! `admit --base origin/main`. The catalog's lookup of the names
//! that record may cite reads the declaration ahead of the admission's first question to Git,
//! which asks for the base, and the check of the declaration's `blocked` mapping stands behind
//! that question. A stand-in for Git, first on the tool's search path, therefore changes the
//! file between those two uses at its first call, and hands every question on to Git. The
//! pointer rule reads the same file on its own where a ledger's entry asks it to; the fixture's
//! ledgers hold no such entry, so no case here runs that read.
//!
//! The case of the one read of the workflow changes that file by the same stand-in. The
//! admission takes the jobs' table from the workflow ahead of its first question to Git and the
//! path list of the `evidence-quint` upload behind it.
//!
//! The cases of the link policy put a link, a file, a FIFO or nothing where the declaration or
//! its directory stands and run `admit` with no base, which asks Git nothing. So does the case
//! of a lane that no record names, which keeps the fixture's credit step under three spellings
//! of its condition over a checkout with no Quint record and no declaration.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, Mode, mkfifoat};

use super::json::{self, Value};
use super::pointer::{self, EXPECTED, WORKFLOW};
use super::row::{member, text};
use super::runner::{Seam, committed};
use super::{CRASH, CommandLine, NOTICE};

/// A case that the fixture's Quint record cites and the checkout's declaration lists.
const CITED: &str = "binder-reach-guarded-unlink";

/// The lane's fault for a `blocked` mapping that holds an empty gate or names a case the
/// declaration does not list.
pub(super) const EMPTY_GATE: &str = "the blocked mapping names an undeclared case or empty gate";

const CATALOG: &str = "verification/obligations.json";

/// The join's five saved files, which an `evidence-quint` upload lists beside the directory
/// of the shard runs or without it.
const SAVED: [&str; 5] = [
    "report.json",
    "receipt.json",
    "credit.json",
    "pins.txt",
    "quint-shards.json",
];

/// A glob spelling of the directory of the shard runs in the upload's list. The upload action
/// would expand it to the files of the shard runs, and the admission, which expands no glob,
/// reads it as no name of the directory.
const GLOB: [&str; 1] = ["shards/**"];

/// How a run ends in the crash of a declaration that cannot be read, with the checkout's top
/// written as [`said`] writes it.
const UNREADABLE: &str =
    "verify-receipts: crash: unreadable <top>/verification/quint/expected.json: ";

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

/// `checkout` builds the pointer cases' fixture at `checkout` below `scratch` and returns its
/// top. Its workflow's `evidence-quint` upload lists the directory of the shard runs, or the
/// names of `unlisted` in the directory's place.
fn checkout(scratch: &Path, unlisted: Option<&[&str]>) -> PathBuf {
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    pointer::fixture(&top);
    if let Some(names) = unlisted {
        super::unlisted(&top, names);
    }
    top
}

/// `saved` is the upload's list for [`checkout`]: the directory of the shard runs where
/// `listed` holds, and the join's five saved files in the directory's place otherwise.
fn saved(listed: bool) -> Option<&'static [&'static str]> {
    (!listed).then_some(&SAVED[..])
}

/// `moving` is a search path on which a stand-in for Git, written below `scratch`, comes first.
/// At its first call the stand-in renames `from` to `to`, and it hands every question on to Git.
fn moving(scratch: &Path, from: &Path, to: &Path) -> OsString {
    let bin = scratch.join("bin");
    fs::create_dir_all(&bin).expect("the stand-in's directory is made");
    let (from, to) = (from.display().to_string(), to.display().to_string());
    assert!(
        !from.contains('\'') && !to.contains('\''),
        "the shell text quotes each path whole"
    );
    let stand_in = format!(
        "#!/bin/sh\nif [ -e '{from}' ]; then mv '{from}' '{to}'; fi\nPATH=/usr/bin:/bin exec git \"$@\"\n"
    );
    crate::stand_in::executable(&bin.join("git"), &stand_in);
    let mut search = bin.into_os_string();
    search.push(":/usr/bin:/bin");
    search
}

/// `based` runs `admit --base origin/main` on the checkout at `top` under the search path
/// `search`, and returns the run's exit status and its standard output with the lines that
/// [`said`] keeps.
fn based(top: &Path, search: OsString) -> (u8, Vec<u8>, Vec<String>) {
    let args = ["admit", "--base", "origin/main"].map(OsString::from);
    let (code, stdout, stderr) = CommandLine.run(top, &args, &[("PATH".into(), search)]);
    (code, stdout, said(top, stderr))
}

/// `admitted` runs the admission over the fixture of [`checkout`] with `first` as its Quint
/// declaration, and returns the run's exit status with the lines of its standard error that
/// [`said`] keeps. With a change `between`, Git's stand-in
/// makes it at its first call, and the declaration's path is held to the change behind the
/// run, so a run that asked Git nothing fails the case.
fn admitted(first: &str, listed: bool, between: Option<Between<'_>>) -> (u8, Vec<String>) {
    let (scratch, _removed) = CommandLine.scratch();
    let top = checkout(&scratch, saved(listed));
    pointer::write(&top, EXPECTED, first);
    committed(&top).expect("the fixture is committed as the base");
    let (declared, aside) = (top.join(EXPECTED), scratch.join("aside.json"));
    let search = match &between {
        Some(Between::Replaced(second)) => {
            fs::write(&aside, second).expect("the second version is written");
            moving(&scratch, &aside, &declared)
        }
        Some(Between::Removed) => moving(&scratch, &declared, &aside),
        None => OsString::from("/usr/bin:/bin"),
    };
    let (code, _, said) = based(&top, search);
    let stands = fs::read_to_string(&declared).ok();
    match between {
        Some(Between::Replaced(second)) => {
            assert_eq!(stands.as_deref(), Some(second), "the file was replaced");
        }
        Some(Between::Removed) => assert_eq!(stands, None, "the file was removed"),
        None => assert_eq!(stands.as_deref(), Some(first), "the file stands"),
    }
    (code, said)
}

/// `said` is the lines of a run's standard error that are a crash or the `saved-join-only`
/// notice, with the checkout's top written `<top>`: in a line's own words, and inside the
/// `repr` of the declaration's path, which the reason of a failed open ends in and which is
/// written here as that path in single quotes.
fn said(top: &Path, stderr: Vec<u8>) -> Vec<String> {
    let stderr = String::from_utf8(stderr).expect("the notices are UTF-8");
    let declared = top.join(EXPECTED).display().to_string();
    let quoted = super::python::repr_3_9(&Value::String(declared.as_str().into()));
    let shown = stderr
        .replace(&quoted, &format!("'<top>/{EXPECTED}'"))
        .replace(&top.display().to_string(), "<top>");
    let said = shown
        .lines()
        .filter(|line| line.starts_with(CRASH) || line.starts_with(NOTICE));
    said.map(str::to_owned).collect()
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

/// The jobs' table and the upload's path list are judged of one version of the workflow. One
/// version lists the directory of the shard runs, and the other lists the join's five saved files
/// and holds a second credited job, which no record names. Each in turn is the first version and is
/// replaced by the other behind the read for the jobs. The refusal of that job as an uncovered lane
/// and the `saved-join-only` notice of the fixture's one record, which
/// no gate withholds, both follow the first version: an admission that read the file again for the
/// upload, or that took the jobs of the later version, would part the two.
#[test]
fn the_admission_judges_the_upload_of_the_workflow_it_read_for_its_jobs() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = checkout(&scratch, None);
    pointer::write(&top, EXPECTED, &declaration(&[("blocked", "{}")]));
    let path = top.join(WORKFLOW);
    let read = || fs::read_to_string(&path).expect("the workflow reads");
    let listing = read();
    super::unlisted(&top, &SAVED);
    // `QUINT_JOB` opens the job and the fixture's upload is a further step behind it, so the second
    // job stands ahead: in both versions the upload is a step of `quint`.
    let extra = pointer::QUINT_JOB.replace("quint", "extra");
    let unlisting = read().replace(pointer::QUINT_JOB, &(extra + pointer::QUINT_JOB));
    let (ahead, _) = unlisting
        .split_once("evidence-quint-")
        .expect("the upload stands");
    let job = ahead
        .lines()
        .rfind(|line| line.starts_with("  ") && !line.starts_with("   "));
    assert_eq!(job, Some("  quint:"), "the upload is a step of its job");
    committed(&top).expect("the fixture is committed as the base");
    let ended = [(&listing, &unlisting), (&unlisting, &listing)].map(|(first, second)| {
        pointer::write(&top, WORKFLOW, first);
        let aside = scratch.join("aside.yml");
        fs::write(&aside, second).expect("the second version is written");
        let (code, stdout, said) = based(&top, moving(&scratch, &aside, &path));
        assert_eq!(&read(), second, "the file was replaced");
        (code, refusals(&stdout), said)
    });
    let reason = "no record names the credited lane extra; its credit step would credit nothing";
    let uncovered = vec![("uncovered-lane".into(), "extra".into(), reason.to_owned())];
    let held = [
        (0, Vec::new(), Vec::new()),
        (1, uncovered, vec![super::noticed()]),
    ];
    assert_eq!(ended, held);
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
    let repeat = (2, vec![format!("{UNREADABLE}repeated member blocked")]);
    assert_eq!(ended, [repeat.clone(), repeat]);
}

/// What stands where the checkout holds the declaration.
#[derive(Clone, Copy, Debug)]
enum Place<'a> {
    /// A regular file at the path that holds this text.
    Text(&'a str),
    /// A link at the file to a readable declaration outside the checkout.
    LeafLink,
    /// A link at the file's directory, `verification/quint`, to a directory outside the
    /// checkout that holds a readable declaration.
    ParentLink,
    /// A link at the file to a name that no entry bears.
    Dangling,
    /// A link at the file to itself.
    Looping,
    /// A regular file at `verification/quint`, where the declaration's directory stands.
    FileAtDirectory,
    /// A FIFO at the file, which no process holds open.
    Fifo,
    /// No entry at the file.
    NoFile,
    /// No entry at `verification/quint`.
    NoDirectory,
}

/// `recordless` takes the fixture's one Quint record out of the catalog of the checkout at
/// `top`.
fn recordless(top: &Path) {
    let text = fs::read_to_string(top.join(CATALOG)).expect("the catalog reads");
    let Ok(Value::Object(mut catalog)) = json::parse(&text) else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(records)) = catalog.get_mut("records") else {
        panic!("the catalog holds its records");
    };
    let quint = Value::String("quint".into());
    let held = records.len();
    records.retain(
        |record| !matches!(record, Value::Object(record) if record.get("job") == Some(&quint)),
    );
    assert_eq!(
        records.len() + 1,
        held,
        "the fixture holds one Quint record"
    );
    pointer::write(top, CATALOG, &json::line(&Value::Object(catalog)));
}

/// `unrecorded` takes the fixture's one Quint record out of the catalog of the checkout at
/// `top`, by [`recordless`], and gives its workflow the recorded checkout's `quint` job, which
/// holds no credit step, and the recorded gate's `needs`, which name no `quint`: the admission
/// refuses a lane whose job starts the credit command and that no record names, and the
/// checkout is otherwise one it admits.
fn unrecorded(top: &Path) {
    recordless(top);
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the workflow reads");
    let uncredited = workflow
        .replace(pointer::QUINT_JOB, "  quint:\n    steps:\n")
        .replace("asan, qemu, quint]", "asan, qemu]");
    assert_ne!(uncredited, workflow, "the fixture credits the quint lane");
    pointer::write(top, WORKFLOW, &uncredited);
}

/// `placed` is [`placed_under`] with the upload's list of [`saved`] for `listed`.
fn placed(place: Place<'_>, listed: bool, record: bool) -> (u8, Vec<String>) {
    placed_under(place, saved(listed), record)
}

/// `placed_under` runs `admit` over the fixture of [`checkout`], whose upload lists the
/// directory of the shard runs or the names of `unlisted` in its place, with `place` where its
/// declaration stood, with the fixture's one Quint record in its catalog where `record` holds
/// and over the checkout of [`unrecorded`] otherwise. It returns the run's exit status with the
/// lines of its standard error that [`said`] keeps. The declaration that a link leads to is
/// the fixture's own, which the admission passes.
fn placed_under(place: Place<'_>, unlisted: Option<&[&str]>, record: bool) -> (u8, Vec<String>) {
    let (scratch, _removed) = CommandLine.scratch();
    let top = checkout(&scratch, unlisted);
    if !record {
        unrecorded(&top);
    }
    let declared = top.join(EXPECTED);
    let folder = declared
        .parent()
        .expect("the declaration stands in a directory");
    let outside = scratch.join("outside");
    let made = match place {
        Place::Text(text) => fs::write(&declared, text),
        Place::LeafLink => {
            fs::rename(&declared, &outside).and_then(|()| symlink(&outside, &declared))
        }
        Place::ParentLink => fs::rename(folder, &outside).and_then(|()| symlink(&outside, folder)),
        Place::Dangling => fs::remove_file(&declared).and_then(|()| symlink("nowhere", &declared)),
        Place::Looping => {
            fs::remove_file(&declared).and_then(|()| symlink("expected.json", &declared))
        }
        Place::FileAtDirectory => fs::rename(folder, &outside)
            .and_then(|()| fs::File::create_new(folder))
            .and_then(|mut file| file.write_all(b"a file\n")),
        Place::Fifo => fs::remove_file(&declared)
            .and_then(|()| Ok(mkfifoat(CWD, &declared, Mode::RUSR | Mode::WUSR)?)),
        Place::NoFile => fs::remove_file(&declared),
        Place::NoDirectory => fs::rename(folder, &outside),
    };
    made.expect("the declaration's place is made");
    let environ = [("PATH".into(), "/usr/bin:/bin".into())];
    let (code, _, stderr) = CommandLine.run(&top, &["admit".into()], &environ);
    (code, said(&top, stderr))
}

/// `unreadable` holds for a run that ended at exit 2 in the one crash of a declaration that
/// cannot be read.
fn unreadable((code, crashes): &(u8, Vec<String>)) -> bool {
    *code == 2 && matches!(crashes.as_slice(), [crash] if crash.starts_with(UNREADABLE))
}

/// The admission reads the declaration through no link below the checkout's top: a link at
/// the file or at its
/// directory is the crash of an unreadable declaration, whether the link leads to a readable
/// declaration outside the checkout, to no entry or to itself, under both answers of the
/// upload, and over a catalog that holds a Quint record as over one that holds none. These
/// are the sixteen rows of four links, two uploads and two catalogs. An admission that
/// followed the link would judge a file that the Quint judge refuses to read, and admit each
/// of the eight checkouts whose link resolves; one that took a link that does not resolve for
/// an absent declaration would admit the checkout with no Quint record under an upload that
/// lists the directory of the shard runs.
#[test]
fn the_admission_reads_the_declaration_through_no_link() {
    let links = [
        Place::LeafLink,
        Place::ParentLink,
        Place::Dangling,
        Place::Looping,
    ];
    let mut other = Vec::new();
    for place in links {
        for (listed, record) in [(true, true), (true, false), (false, true), (false, false)] {
            let ended = placed(place, listed, record);
            if !unreadable(&ended) {
                other.push((place, listed, record, ended));
            }
        }
    }
    let rows = other.len();
    assert!(
        other.is_empty(),
        "{rows} of 16 rows end otherwise: {other:#?}"
    );
}

/// A link at the file that does not resolve, to no entry or to itself, is the crash of an
/// unreadable declaration over the fixture's catalog, whose Quint record makes the catalog's
/// lookup ask for the file, under both answers of the upload.
#[test]
fn a_link_that_does_not_resolve_is_an_unreadable_declaration_where_a_quint_record_asks_for_it() {
    for place in [Place::Dangling, Place::Looping] {
        for listed in [true, false] {
            let ended = placed(place, listed, true);
            assert!(unreadable(&ended), "{place:?}, listed {listed}: {ended:?}");
        }
    }
}

/// A regular file where the declaration's directory stands is the crash of an unreadable
/// declaration, and no absent declaration, under both answers of the upload and over both
/// catalogs. The fixture's workflow is the pointer cases' `.github/workflows/agent-checks.yml`,
/// whose `evidence-quint` upload lists `${{ env.EVIDENCE }}/shards`, and the same file with the
/// five saved files in that line's place. Under the first, the listing upload, with no Quint
/// record in the catalog, an admission that took the failed open for an absent declaration
/// would hold no `blocked` mapping to the lane's validation and admit the checkout.
#[test]
fn a_file_where_the_declaration_s_directory_stands_is_an_unreadable_declaration() {
    let mut other = Vec::new();
    for (listed, record) in [(true, true), (true, false), (false, true), (false, false)] {
        let ended = placed(Place::FileAtDirectory, listed, record);
        if !unreadable(&ended) {
            other.push((listed, record, ended));
        }
    }
    let rows = other.len();
    assert!(
        other.is_empty(),
        "{rows} of 4 rows end otherwise: {other:#?}"
    );
}

/// A FIFO where the declaration stands, with no writer, is the crash of a declaration that is
/// no regular file, and the run ends at once: the admission opens the entry for no data and
/// refuses it by its kind, as the Quint judge refuses it. The four rows are the two answers of
/// the upload over the two catalogs, as for a file where the directory stands: with a Quint
/// record the catalog's lookup asks for the file, and with none the check of the `blocked`
/// mapping does, under the listing upload and under the five saved files alike. An admission
/// that asked the path whether it is a file would take the FIFO for no declaration and admit
/// the checkouts with no record, and one that opened the path for data with an open that
/// waits for a writer, in either branch of that check, would wait until the runner's bound
/// ends the run, which fails the case.
#[test]
fn a_fifo_where_the_declaration_stands_is_an_unreadable_declaration_and_holds_no_run() {
    let crash = (2, vec![format!("{UNREADABLE}it is no regular file")]);
    for (listed, record) in [(true, true), (true, false), (false, true), (false, false)] {
        let ended = placed(Place::Fifo, listed, record);
        assert_eq!(ended, crash, "listed {listed}, record {record}");
    }
}

/// An entry that is absent stays an absent declaration: with no entry at the file, or none at
/// its directory, a checkout with no Quint record and no workflow credit for the lane is
/// admitted, under an upload that lists the directory of the shard runs and under one that
/// lists the five saved files in its place. The one use that needs the file ends in the crash
/// of an absent file: the catalog's lookup over a Quint record, under both answers. An
/// admission that required the declaration wherever the upload's list names no shards
/// directory, whatever the count of Quint records, would end the run of the five saved files
/// over no record in that crash.
#[test]
fn an_absent_declaration_stays_absent_and_a_use_that_needs_the_file_ends_in_its_crash() {
    let absent = format!(
        "{UNREADABLE}[Errno 2] No such file or directory: '<top>/verification/quint/expected.json'"
    );
    let asks = "a Quint record stands in the catalog of a checkout that holds no declaration";
    for place in [Place::NoFile, Place::NoDirectory] {
        for listed in [true, false] {
            let admitted = placed(place, listed, false);
            assert_eq!(admitted, (0, Vec::new()), "{place:?}, listed {listed}");
            let crash = (2, vec![absent.clone()]);
            let ended = placed(place, listed, true);
            assert_eq!(ended, crash, "{asks}: {place:?}, listed {listed}");
        }
    }
}

/// A run with no Quint record and no declaration ends with no error under a glob spelling of
/// the directory of the shard runs, `shards/**`, with no entry at the file and with none at
/// its directory. The admission expands no glob, so that list names no shards directory: over
/// the fixture's one Quint record, which the emptied `blocked` mapping of a declaration that
/// stands does not withhold, it ends at the same exit status with the one `saved-join-only`
/// notice. A declaration that stands is held to the lane's validation also where no Quint
/// record asks for it: an empty gate ends the run over no record in that validation's crash.
/// An admission that required the declaration under such a list whatever the count of Quint
/// records would end the first two runs in the crash of an absent file, one that took the
/// glob for the directory would print no notice in the third, and one that passed over the
/// declaration wherever no record stands would admit the fourth.
#[test]
fn a_run_with_no_quint_record_and_no_declaration_ends_with_no_error_under_a_glob_spelling() {
    for place in [Place::NoFile, Place::NoDirectory] {
        let admitted = placed_under(place, Some(&GLOB), false);
        assert_eq!(admitted, (0, Vec::new()), "{place:?}");
    }
    let unblocked = declaration(&[("blocked", "{}")]);
    let noticed = placed_under(Place::Text(&unblocked), Some(&GLOB), true);
    assert_eq!(noticed, (0, vec![super::noticed()]));
    let gate = (2, vec![format!("{CRASH}{EMPTY_GATE}")]);
    let judged = placed_under(Place::Text(&refused()), Some(&GLOB), false);
    assert_eq!(
        judged, gate,
        "a declaration with an empty gate stands over a catalog that holds no Quint record"
    );
}

/// The step of the fixture's `quint` job that starts the credit command, to its condition, as
/// [`pointer::QUINT_JOB`] spells it.
const CREDIT_STEP: &str = "      - name: Credit the lane\n        if: always()\n";

/// `refusals` is the refusals of the report on a run's standard output, each by its code, its
/// record and its reason, in the report's order.
fn refusals(stdout: &[u8]) -> Vec<(String, String, String)> {
    let report = std::str::from_utf8(stdout).expect("the report is UTF-8");
    let report = json::parse(report).expect("the report is JSON");
    let Value::Array(refusals) = member(&report, "refusals") else {
        panic!("the report holds its refusals");
    };
    let read = |refusal: &Value| {
        let field = |name| text(member(refusal, name));
        (field("code"), field("record"), field("reason"))
    };
    refusals.iter().map(read).collect()
}

/// A lane whose job starts the credit command stands under a record of the catalog or is
/// refused as uncovered, whatever the spelling of the condition of its credit step. The
/// fixture keeps the credit step of its `quint` job and loses its one Quint record and its
/// declaration. The step's condition stands as the fixture spells it, `if: always()`, then
/// with a second space behind the colon, then as an expression. Each run ends at exit 1 in
/// the one refusal `uncovered-lane` under the lane's name, with no crash, under the upload
/// that lists the directory of the shard runs and under the glob spelling. An admission that
/// finds a lane's credit step by the one exact text `if: always()` reads no credit step under
/// the other two spellings, passes over the lane and admits the checkout at exit 0.
#[test]
fn a_lane_whose_job_starts_the_credit_command_is_uncovered_under_each_spelling_of_its_condition() {
    let reason = "no record names the credited lane quint; its credit step would credit nothing";
    let uncovered = vec![("uncovered-lane".into(), "quint".into(), reason.to_owned())];
    assert_eq!(pointer::QUINT_JOB.matches(CREDIT_STEP).count(), 1);
    for condition in ["if: always()", "if:  always()", "if: ${{ always() }}"] {
        let step = CREDIT_STEP.replace("if: always()", condition);
        let job = pointer::QUINT_JOB.replace(CREDIT_STEP, &step);
        for unlisted in [None, Some(&GLOB[..])] {
            let (scratch, _removed) = CommandLine.scratch();
            let top = checkout(&scratch, unlisted);
            recordless(&top);
            fs::remove_file(top.join(EXPECTED)).expect("the declaration is removed");
            let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the workflow reads");
            assert_eq!(workflow.matches(pointer::QUINT_JOB).count(), 1);
            pointer::write(&top, WORKFLOW, &workflow.replace(pointer::QUINT_JOB, &job));
            let environ = [("PATH".into(), "/usr/bin:/bin".into())];
            let (code, stdout, stderr) = CommandLine.run(&top, &["admit".into()], &environ);
            let ended = (code, refusals(&stdout), said(&top, stderr));
            let held: (u8, Vec<(String, String, String)>, Vec<String>) =
                (1, uncovered.clone(), Vec::new());
            assert_eq!(ended, held, "{condition:?}, {unlisted:?}");
        }
    }
}

/// Over a Quint record that fails the catalog's shape rule, with the fixture's credit step
/// and no declaration, under the glob spelling of the directory of the shard runs, the run
/// ends at exit 1 with its two refusals and no crash: the record's own, `malformed-record`,
/// and `uncovered-lane` for the lane, which no shape-valid record names. Its report lists no
/// record under `saved-join-only`. An admission whose check of the saved join required the
/// declaration over no shape-valid Quint record, or whose catalog stage asked for it on a
/// malformed record or on an uncovered lane, would end the run at exit 2 in the crash of the
/// absent file, ahead of its report, and one that lost its refusals behind the passed check
/// would end it at exit 0.
#[test]
fn a_malformed_quint_record_over_no_declaration_ends_in_its_refusals_and_no_crash() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = checkout(&scratch, Some(&GLOB));
    let catalog = fs::read_to_string(top.join(CATALOG)).expect("the catalog reads");
    let Ok(Value::Object(mut catalog)) = json::parse(&catalog) else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(records)) = catalog.get_mut("records") else {
        panic!("the catalog holds its records");
    };
    let quint = Value::String("quint".into());
    let mut emptied = 0;
    for record in records {
        let Value::Object(record) = record else {
            continue;
        };
        if record.get("job") == Some(&quint) {
            record.insert("tests", Value::Array(Vec::new()));
            record.insert("controls", Value::Array(Vec::new()));
            emptied += 1;
        }
    }
    assert_eq!(emptied, 1, "the fixture holds one Quint record");
    pointer::write(&top, CATALOG, &json::line(&Value::Object(catalog)));
    fs::remove_file(top.join(EXPECTED)).expect("the declaration is removed");
    let environ = [("PATH".into(), "/usr/bin:/bin".into())];
    let (code, stdout, stderr) = CommandLine.run(&top, &["admit".into()], &environ);
    assert_eq!((code, said(&top, stderr)), (1, Vec::new()));
    let refused = refusals(&stdout);
    let named: Vec<(&str, &str)> = refused
        .iter()
        .map(|(code, record, _)| (code.as_str(), record.as_str()))
        .collect();
    assert_eq!(
        named,
        [
            ("malformed-record", pointer::RECORD),
            ("uncovered-lane", "quint")
        ]
    );
    assert!(
        refused[0].2.contains("needs a test or a control"),
        "{refused:?}"
    );
    let report = std::str::from_utf8(&stdout).expect("the report is UTF-8");
    let report = json::parse(report).expect("the report is JSON");
    assert_eq!(
        member(&report, "saved-join-only"),
        &Value::Array(Vec::new())
    );
}
