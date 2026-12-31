//! The comparison of a directory with a commit's entries, `Side::departs` of the pointer rule's
//! sides, over scratch repositories: what it names of a tracked link and what it reads for it,
//! and how it holds an entry to the commit under a name of any spelling.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::contract_tests::stand_in;
use super::pointer_sides::{Stands, Tree};
use crate::environ::Environ;
use crate::measurement_frame::tracked_tree::{commit, environ, git, repository, starts};
use crate::paths::tests::Scratch;

/// What the comparison of the directory at `top` with `commit` names: the entry, and for one
/// it does not read, why.
fn compared(top: &Path, environ: &Environ, commit: &str) -> Option<(String, Option<&'static str>)> {
    let side = Tree::new(top, environ).at(commit);
    side.departs(Stands::Stored)
        .expect("the comparison is made")
}

/// The entry that the comparison of the directory at `top` with `commit` names.
fn departs(top: &Path, environ: &Environ, commit: &str) -> Option<String> {
    compared(top, environ, commit).map(|(file, _)| file)
}

/// A tracked link is read where the commit lists it: in its directory, opened through no link.
/// A directory that became a link to another directory, which holds a link of the same target's
/// text, is no directory of the commit, so the entry is named, where a read of the joined path
/// follows the link above the entry and finds the commit's target. A link at the top is read as
/// before: one that stands as the commit lists it passes, and one to another target is named.
#[test]
fn a_tracked_link_is_read_below_a_directory_that_no_link_stands_for() {
    let scratch = repository("sides-link-parent", &[("plain.txt", b"text\n")]);
    let top = scratch.0.as_path();
    fs::create_dir(top.join("held")).expect("the directory is made");
    symlink("../plain.txt", top.join("held/alias")).expect("the link is made");
    symlink("plain.txt", top.join("near")).expect("the link is made");
    let base = commit(top, "base");
    let environ = environ();
    assert_eq!(departs(top, &environ, &base), None);

    fs::rename(top.join("held"), top.join("moved")).expect("the directory moves");
    symlink("moved", top.join("held")).expect("a link takes the directory's place");
    let through = fs::read_link(top.join("held/alias")).expect("the joined path reads a link");
    assert_eq!(through, Path::new("../plain.txt"));
    assert_eq!(
        departs(top, &environ, &base).as_deref(),
        Some("\"held/alias\"")
    );

    fs::remove_file(top.join("held")).expect("the link is removed");
    fs::rename(top.join("moved"), top.join("held")).expect("the directory moves back");
    assert_eq!(departs(top, &environ, &base), None);
    fs::remove_file(top.join("near")).expect("the link is removed");
    symlink("held/alias", top.join("near")).expect("a link to another target is made");
    assert_eq!(departs(top, &environ, &base).as_deref(), Some("\"near\""));
}

/// The words that commit the index as it stands, with no file of the directory added to it.
const COMMITTING: [&str; 9] = [
    "-c",
    "user.name=case",
    "-c",
    "user.email=case@example.com",
    "commit",
    "--quiet",
    "--no-verify",
    "-m",
    "a listed entry",
];
/// A comparison starts no filter of Git's and takes no conversion: a file that a checkout converted
/// is named, in a tree as it is stored and in one as it was checked out, and the clean filter that
/// the caller's configuration gives its path leaves no mark. The two differ by a submodule's entry
/// alone, for which a checkout writes nothing. A tree with neither passes as it was checked out until
/// a file changes in its bytes or its execute bit.
#[test]
fn a_comparison_starts_no_filter_and_names_a_file_that_a_checkout_converted() {
    let attributes = b"a.txt text eol=crlf filter=marks\n";
    let files: [(&str, &[u8]); 3] = [
        (".gitattributes", attributes),
        ("a.txt", b"one\n"),
        ("b.txt", b"two\n"),
    ];
    let scratch = repository("sides-converted", &files);
    let (top, environ) = (scratch.0.as_path(), environ());
    let module = format!("160000,{},module", commit(top, "files"));
    git(top, &["update-index", "--add", "--cacheinfo", &module]);
    git(top, &COMMITTING);
    let head = git(top, &["rev-parse", "HEAD"]).stdout;
    let head = String::from_utf8(head)
        .expect("an id is text")
        .trim_end()
        .to_owned();
    let place = |name: &str| top.join(name);
    let mark = place(".git/mark");
    let clean = format!("touch '{}' && cat", mark.display());
    git(top, &["config", "filter.marks.clean", &clean]);
    let named = |stands| {
        let compared = Tree::new(top, &environ).at(&head).departs(stands);
        compared
            .expect("the comparison is made")
            .map(|(file, _)| file)
    };
    assert_eq!(named(Stands::Stored).as_deref(), Some("\"module\""));
    assert_eq!(named(Stands::CheckedOut), None);
    fs::write(place("b.txt"), "three\n").expect("it is written");
    assert_eq!(named(Stands::CheckedOut).as_deref(), Some("\"b.txt\""));
    fs::write(place("b.txt"), "two\n").expect("it is written back");
    for (mode, wanted) in [(0o755, Some("\"b.txt\"")), (0o644, None)] {
        fs::set_permissions(place("b.txt"), fs::Permissions::from_mode(mode)).expect("its mode");
        assert_eq!(named(Stands::CheckedOut).as_deref(), wanted, "{mode:o}");
    }
    fs::remove_file(place("a.txt")).expect("it is taken away");
    git(top, &["checkout", "--", "a.txt"]);
    assert_eq!(fs::read(place("a.txt")).expect("it reads"), b"one\r\n");
    let _ = fs::remove_file(&mark);
    for stands in [Stands::Stored, Stands::CheckedOut] {
        assert_eq!(named(stands).as_deref(), Some("\"a.txt\""));
    }
    assert!(!mark.exists(), "the comparison started the filter");
}

/// The bytes of the longest target a link holds, as the case states it: the system's bound on
/// a path counts the byte that ends one.
const TARGET: usize = libc::PATH_MAX as usize - 1;

/// `listed` commits the index of `top` with one more entry, `name` under `mode` with the blob
/// of the directory's file `file`, adds no file of the directory to it, and returns the commit.
fn listed(top: &Path, mode: &str, file: &str, name: &str) -> String {
    let id = git(top, &["hash-object", "-w", file]).stdout;
    let entry = format!("{mode},{},{name}", String::from_utf8_lossy(&id).trim());
    git(top, &["update-index", "--add", "--cacheinfo", &entry]);
    git(top, &COMMITTING);
    let head = git(top, &["rev-parse", "HEAD"]).stdout;
    String::from_utf8_lossy(&head).trim().to_owned()
}

/// An entry the commit lists as a link is read as a target only where a link can hold its
/// blob: a blob of more bytes than the longest target is the target of no link, so the entry is
/// named ahead of any read of the blob, whatever stands at its name. The reads are counted by
/// a stand-in for Git that logs each child: one child prints the blob of a link that stands as
/// listed and of a listed link of the longest target, where a regular file stands at the name,
/// and no child prints a blob of one byte more.
#[test]
fn a_listed_link_s_blob_that_no_target_holds_is_named_ahead_of_its_read() {
    let scratch = repository("sides-link-size", &[("plain.txt", b"text\n")]);
    let top = scratch.0.as_path();
    symlink("plain.txt", top.join("near")).expect("the link is made");
    let short = commit(top, "a link");
    let bin = Scratch::new("sides-link-size-bin");
    let log = bin.0.join("git.log");
    let given = stand_in(&bin.0, &log, "");
    let printed = |commit: &str| {
        let _ = fs::remove_file(&log);
        let named = departs(top, &given, commit);
        let prints = |line: &String| line.starts_with("cat-file blob ");
        (named, starts(&log).into_iter().filter(prints).count())
    };
    assert_eq!(printed(&short), (None, 1));

    let lists = |bytes: usize| {
        fs::write(top.join("long"), vec![b'a'; bytes]).expect("the file is written");
        listed(top, "120000", "long", "long")
    };
    let named = Some("\"long\"".to_owned());
    assert_eq!(printed(&lists(TARGET)), (named.clone(), 1));
    assert_eq!(printed(&lists(TARGET + 1)), (named, 0));
}

/// The whole-tree comparison holds each entry to the commit under the name's own bytes,
/// whatever the name's spelling. The tree tracks names that hold a tab, a byte that is no
/// UTF-8 and the bytes of an encoded surrogate, in files, directories and links. As the commit
/// lists it the tree is passed, at its start and behind each change's undoing; a change of a
/// file's bytes, of a file's execute bit and of a link's target, in a directory and at the
/// top, is named as a difference by the changed entry's own name, escaped. The commit's first
/// entry is such a name that stays as listed, so a comparison that ends at the first name it
/// does not read names that entry each time: it refuses the unchanged tree and misses each
/// change behind it.
#[test]
fn an_entry_is_compared_under_its_name_s_own_bytes_whatever_its_spelling() {
    const KEPT: &[u8] = b"a\tkept";
    const BYTES: &[u8] = b"b\xffytes";
    const MODE: &[u8] = b"c\xed\xb2\x80/m\tode";
    const LINK: &[u8] = b"d\xff/l\tink";
    const NEAR: &[u8] = b"e\xffnear";
    let scratch = repository("sides-name-bytes", &[("plain.txt", b"text\n")]);
    let top = scratch.0.as_path();
    let at = |name: &[u8]| top.join(OsStr::from_bytes(name));
    for name in [KEPT, BYTES, MODE, LINK] {
        let above = at(name);
        let above = above.parent().expect("a name stands in a directory");
        fs::create_dir_all(above).expect("the directory is made");
    }
    let writes = |name: &[u8], text: &str| fs::write(at(name), text).expect("the file is written");
    let links = |name: &[u8], target: &str| {
        let _ = fs::remove_file(at(name));
        symlink(target, at(name)).expect("the link is made");
    };
    let runs = |mode: u32| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(at(MODE), mode).expect("the mode is set");
    };
    for name in [KEPT, BYTES, MODE] {
        writes(name, "text\n");
    }
    links(LINK, "../plain.txt");
    links(NEAR, "plain.txt");
    let base = commit(top, "names of every spelling");
    let environ = environ();
    let mut found = vec![compared(top, &environ, &base)];
    let mut after = |changed: &dyn Fn(), undone: &dyn Fn()| {
        changed();
        found.push(compared(top, &environ, &base));
        undone();
        found.push(compared(top, &environ, &base));
    };
    after(&|| writes(BYTES, "other\n"), &|| writes(BYTES, "text\n"));
    after(&|| runs(0o755), &|| runs(0o644));
    after(&|| links(LINK, "../other"), &|| links(LINK, "../plain.txt"));
    after(&|| links(NEAR, "other"), &|| links(NEAR, "plain.txt"));
    let differs = |name: &str| Some((name.to_owned(), None));
    let expected = [
        None,
        differs("\"b\\xffytes\""),
        None,
        differs("\"c\\xed\\xb2\\x80/m\\tode\""),
        None,
        differs("\"d\\xff/l\\tink\""),
        None,
        differs("\"e\\xffnear\""),
        None,
    ];
    assert_eq!(found, expected);
}

/// A name that no walk below the top takes is one the comparison does not read: its entry is
/// named with that reason and never as a difference, whatever the directory holds. The name
/// here holds more bytes than the rule reads of a path, and is shown cut.
#[test]
fn a_listed_name_that_no_walk_takes_is_named_as_one_the_comparison_does_not_read() {
    let scratch = repository("sides-name-long", &[("plain.txt", b"text\n")]);
    let top = scratch.0.as_path();
    let long = vec!["d".repeat(200); 21].join("/");
    let head = listed(top, "100644", "plain.txt", &long);
    let shown = format!("{:?} and {} more bytes", &long[..256], long.len() - 256);
    let why = "stands under a name the rule reads as no path, so the rule cannot hold it to the base's entry";
    assert_eq!(compared(top, &environ(), &head), Some((shown, Some(why))));
}
