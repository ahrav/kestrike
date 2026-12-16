//! The copy's unit cases: the files every receipt binds stand in the checkout under the names the
//! judge reads them by, the places where a mutant's old text starts, and the record of a worktree
//! in Git's listing.

use std::path::Path;

use super::{BUILT, Mutant, OWN, PINNED, bound, changed, lists};

fn mutant(old: &str, new: &str) -> Mutant {
    Mutant {
        path: "table.rs".to_owned(),
        old: old.to_owned(),
        new: new.to_owned(),
        expect: "the buffer stays attached".to_owned(),
    }
}

#[test]
fn the_pin_files_and_the_judge_s_own_files_stand_in_the_checkout() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let top = top.canonicalize().expect("the checkout's top resolves");
    let digests = bound(&top).expect("the bound files are read");
    for path in PINNED {
        assert!(digests.contains_key(path), "{path} is no bound file");
    }
    for own in ["mod.rs", "copy.rs", "recorded.json"] {
        let path = format!("{OWN}/{own}");
        assert!(digests.contains_key(&path), "{path} is no bound file");
    }
    assert!(digests.values().all(|digest| digest.len() == 64));
    for built in BUILT {
        assert!(top.join(built).exists(), "{built} stands in no checkout");
    }
    assert!(
        Path::new(OWN).starts_with(BUILT[2]),
        "the judge's directory is no part of the compared sources"
    );
}

/// An old text that opens with white space names a line by its indentation. Of two equal
/// statements at two depths, the one whose line the old text opens is changed and the deeper line
/// keeps its bytes, though a plain search finds the text inside the deeper line too.
#[test]
fn an_indented_old_text_is_taken_at_a_line_s_start_alone() {
    let shallow = "        command.buffer.detach(pools);\n";
    let deep = "            command.buffer.detach(pools);\n";
    let text = format!("fn timed_out() {{\n{deep}}}\nfn cancel() {{\n{shallow}}}\n");
    assert_eq!(
        text.matches(shallow.trim_end()).count(),
        2,
        "a plain search"
    );
    let taken = changed(
        &text,
        &mutant(shallow.trim_end(), "        command.buffer.keep();"),
    );
    let kept = format!(
        "fn timed_out() {{\n{deep}}}\nfn cancel() {{\n        command.buffer.keep();\n}}\n"
    );
    assert_eq!(taken, Ok(kept));

    let first = changed(
        &format!("{shallow}{deep}"),
        &mutant(shallow.trim_end(), "x"),
    );
    assert_eq!(
        first,
        Ok(format!("x\n{deep}")),
        "a start at the text's start"
    );
    let tabbed = changed("a\n\tb;\n\t\tb;\n", &mutant("\tb;", "\tc;"));
    assert_eq!(tabbed, Ok("a\n\tc;\n\t\tb;\n".to_owned()));
}

/// The same statement without its leading white space stands in both lines and is refused with
/// the count 2, and an indented old text that opens two lines is refused as well.
#[test]
fn an_old_text_that_starts_at_two_places_is_refused_with_its_count() {
    let shallow = "        command.buffer.detach(pools);\n";
    let deep = "            command.buffer.detach(pools);\n";
    let text = format!("{deep}{shallow}");
    let bare = mutant("command.buffer.detach(pools);", "command.buffer.keep();");
    assert_eq!(changed(&text, &bare), Err(2));
    let twice = format!("{shallow}{deep}{shallow}");
    let indented = mutant(shallow.trim_end(), "        command.buffer.keep();");
    assert_eq!(changed(&twice, &indented), Err(2));
    let inside = mutant(" detach", " keep");
    assert_eq!(
        changed("a detach\nb detach\n", &inside),
        Err(0),
        "an indented old text that opens no line"
    );
}

/// An old text that overlaps itself is counted at each place where it starts, so `aa` stands
/// twice in `aaa`, and an empty or absent old text stands nowhere.
#[test]
fn an_old_text_is_counted_at_each_start_overlapping_starts_among_them() {
    assert_eq!(changed("xaaay", &mutant("aa", "b")), Err(2));
    assert_eq!(changed("xaay", &mutant("aa", "b")), Ok("xby".to_owned()));
    assert_eq!(changed("xaay", &mutant("", "b")), Err(0));
    assert_eq!(changed("xaay", &mutant("c", "b")), Err(0));
    assert_eq!(
        changed("\u{e9}a", &mutant("a", "b")),
        Ok("\u{e9}b".to_owned())
    );
}

/// Git ends each record of the listing with a NUL, so a worktree whose path holds a line feed is
/// found as one record, and a path that only opens another's is not.
#[test]
fn a_worktree_whose_path_holds_a_line_feed_is_found_in_the_listing() {
    let tree = Path::new("/tmp/judge\nrow/tree");
    let listing = "worktree /repo\0HEAD 0123\0branch refs/heads/main\0\0\
                   worktree /tmp/judge\nrow/tree\0HEAD 4567\0detached\0\0";
    assert!(lists(listing, tree));
    assert!(!lists(listing, Path::new("/tmp/judge")));
    assert!(!lists(listing, Path::new("/tmp/judge\nrow")));
    let by_lines = listing.replace('\0', "\n");
    assert!(
        !lists(&by_lines, tree),
        "a listing of lines names no path with a line feed"
    );
}
