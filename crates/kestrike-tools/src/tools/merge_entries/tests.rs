use std::ffi::OsString;
use std::path::Path;

use super::run;
use crate::paths::tests::Scratch;

/// Writes the three versions, starts the tool on them as Git starts a merge driver, with `rest` behind
/// the three files, and returns its status with the text it left in OURS.
fn driven(label: &str, [base, ours, theirs]: [&str; 3], rest: &[&str]) -> (u8, String) {
    let scratch = Scratch::new(label);
    let files = ["base", "ours", "theirs"].map(|name| scratch.0.join(name));
    for (file, text) in files.iter().zip([base, ours, theirs]) {
        std::fs::write(file, text).unwrap();
    }
    let args: Vec<OsString> = (files.iter().map(OsString::from))
        .chain(rest.iter().map(OsString::from))
        .collect();
    let status = run(Path::new("."), &args);
    (status, std::fs::read_to_string(&files[1]).unwrap())
}

/// A plain merge leaves a conflict here and exits 1, and a union merge writes OURS' entry first.
#[test]
fn entries_that_both_sides_add_at_one_place_all_stand_with_the_merged_in_side_s_first() {
    let base = "# Decisions\n\n- first\n\n## Next\n\n- other\n";
    let ours = "# Decisions\n\n- first\n- ours\n\n## Next\n\n- other\n";
    let theirs = "# Decisions\n\n- first\n- theirs\n- theirs again\n\n## Next\n\n- other\n";
    let joined = "# Decisions\n\n- first\n- theirs\n- theirs again\n- ours\n\n## Next\n\n- other\n";
    assert_eq!(
        driven("merge-entries-added", [base, ours, theirs], &[]),
        (0, joined.to_owned())
    );
}

/// A union merge exits 0 here with both versions of the entry as two entries.
#[test]
fn an_entry_that_both_sides_changed_stays_a_conflict_with_its_three_versions() {
    let base = "- first\n- the entry as it stood\n- last\n";
    let ours = "- first\n- the entry as ours reads\n- last\n- ours\n";
    let theirs = "- first\n- the entry as theirs reads\n- last\n- theirs\n";
    let left = concat!(
        "- first\n",
        "<<<<<<<<< HEAD\n",
        "- the entry as ours reads\n",
        "||||||||| base of both\n",
        "- the entry as it stood\n",
        "=========\n",
        "- the entry as theirs reads\n",
        ">>>>>>>>> landing\n",
        "- last\n",
        "- theirs\n",
        "- ours\n",
    );
    assert_eq!(
        driven(
            "merge-entries-changed",
            [base, ours, theirs],
            &["9", "base of both", "HEAD", "landing"]
        ),
        (1, left.to_owned())
    );
}

/// A join that concatenates the two sides writes the shared entry twice.
#[test]
fn an_entry_that_both_sides_added_stands_once() {
    let base = "- first\n";
    let ours = "- first\n- shared\n- ours\n";
    let theirs = "- first\n- shared\n- theirs\n";
    assert_eq!(
        driven("merge-entries-shared", [base, ours, theirs], &["7"]),
        (0, "- first\n- shared\n- theirs\n- ours\n".to_owned())
    );
}

#[test]
fn changes_at_places_apart_merge_with_no_conflict() {
    let base = "- first\n- second\n- third\n- fourth\n- fifth\n";
    let ours = "- first as ours reads\n- second\n- third\n- fourth\n- fifth\n";
    let theirs = "- first\n- second\n- third\n- fourth\n";
    assert_eq!(
        driven("merge-entries-apart", [base, ours, theirs], &[]),
        (
            0,
            "- first as ours reads\n- second\n- third\n- fourth\n".to_owned()
        )
    );
}

/// Git reads a status of 1 to 128 as a conflict and takes OURS as the driver left it, so a failure that
/// exits in that range would hand Git a file with no marker in it as the conflict's text.
#[test]
fn a_failure_exits_above_128_and_another_command_line_2_with_ours_as_it_stood() {
    let versions = ["- first\n", "- first\n- ours\n", "- first\n- theirs\n"];
    for rest in [
        &["0"][..],
        &["seven"],
        &["7", "base"],
        &["7", "a", "b", "c", "d"],
    ] {
        let left = driven("merge-entries-usage", versions, rest);
        assert_eq!(left, (2, versions[1].to_owned()), "{rest:?}");
    }
    let scratch = Scratch::new("merge-entries-absent");
    let ours = scratch.0.join("ours");
    std::fs::write(&ours, versions[1]).unwrap();
    let args = ["absent", "ours", "theirs"].map(|name| OsString::from(scratch.0.join(name)));
    assert_eq!(run(Path::new("."), &args), 129);
    assert_eq!(std::fs::read_to_string(&ours).unwrap(), versions[1]);
    assert_eq!(run(Path::new("."), &args[..2]), 2);
}

/// An inner run with markers of Git's seven bytes reads the quoted marker as the start of a conflict
/// and writes the lines behind it as one side's.
#[test]
fn a_line_of_the_versions_that_reads_as_a_marker_stays_a_line() {
    let quoted = "- first\n<<<<<<< HEAD\n- second\n";
    let ours = format!("{quoted}- ours\n");
    let theirs = format!("{quoted}- theirs\n");
    assert_eq!(
        driven("merge-entries-quoted", [quoted, &ours, &theirs], &[]),
        (0, format!("{quoted}- theirs\n- ours\n"))
    );
}
