//! Each case plants the library's tree of one commit in a Git repository of its own, as raw tree
//! objects so that a name Git's commands refuse can stand in it, and extracts it with
//! [`materialize`]. The extraction's directory is `above/before` in the case's scratch directory,
//! and a case lists `above` to find an entry written outside the extraction.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::temp_dir::make_temp_dir;

use super::{components, materialize};

const FILE: &str = "100644";
const LINK: &str = "120000";
const TREE: &str = "40000";
const SOURCES: &str = "crates/kestrike/src";

/// A tree's entries in their stored order: each one's mode, name and object id.
type Entries<'a> = [(&'a str, &'a [u8], &'a str)];

struct Planted {
    scratch: PathBuf,
}

impl Drop for Planted {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

fn names(directory: &Path) -> Vec<OsString> {
    let mut names: Vec<OsString> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| entry.expect("the entry reads").file_name())
        .collect();
    names.sort();
    names
}

impl Planted {
    fn new() -> Self {
        let scratch = make_temp_dir("base-tree-", &std::env::temp_dir())
            .expect("the scratch directory is made");
        let planted = Self { scratch };
        fs::create_dir(planted.top()).expect("the repository's directory is made");
        fs::create_dir_all(planted.before()).expect("the extraction's directory is made");
        planted.git(&["init", "--quiet"], b"");
        planted
    }

    fn top(&self) -> PathBuf {
        self.scratch.join("repository")
    }

    fn above(&self) -> PathBuf {
        self.scratch.join("above")
    }

    fn before(&self) -> PathBuf {
        self.above().join("before")
    }

    /// `git` runs Git in the repository with `input` as its standard input and returns its
    /// standard output after stripping all trailing line feeds.
    fn git(&self, args: &[&str], input: &[u8]) -> String {
        let child = Command::new("git")
            .arg("-C")
            .arg(self.top())
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_COMMON_DIR")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@invalid")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("git starts");
        let output = crate::git::fed(child, input).expect("git runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "git {args:?}: {said}");
        let printed = String::from_utf8(output.stdout).expect("git prints UTF-8");
        printed.trim_end_matches('\n').to_owned()
    }

    fn blob(&self, bytes: &[u8]) -> String {
        self.git(&["hash-object", "-w", "--stdin"], bytes)
    }

    /// `tree` preserves entry names and order and returns the stored tree's object ID.
    fn tree(&self, entries: &Entries<'_>) -> String {
        let mut object = Vec::new();
        for (mode, name, id) in entries {
            object.extend_from_slice(mode.as_bytes());
            object.push(b' ');
            object.extend_from_slice(name);
            object.push(0);
            object.extend((0..id.len()).step_by(2).map(|at| {
                u8::from_str_radix(&id[at..at + 2], 16).expect("an object id is hexadecimal")
            }));
        }
        let stored = ["hash-object", "-t", "tree", "-w", "--stdin", "--literally"];
        self.git(&stored, &object)
    }

    fn commit(&self, library: &Entries<'_>) -> String {
        let library = self.tree(library);
        let crates = self.tree(&[(TREE, b"kestrike", &library)]);
        let root = self.tree(&[(TREE, b"crates", &crates)]);
        self.git(&["commit-tree", &root, "-m", "a planted tree"], b"")
    }

    fn extracted(&self, library: &Entries<'_>) -> Result<(), String> {
        materialize(&self.top(), &self.commit(library), &self.before())
    }

    fn placed(&self, name: &str) -> PathBuf {
        self.before().join(name)
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.placed(name)).expect("the placed file reads")
    }

    fn target(&self, name: &str) -> PathBuf {
        fs::read_link(self.placed(name)).expect("the placed link reads")
    }
}

fn unplain(name: &str) -> String {
    format!(
        "the merge base's tree lists '{name}', which is no path of plain names under crates/kestrike/"
    )
}

/// A tree entry named `..` gives a listed name that climbs out of the extraction's directory.
#[test]
fn a_name_with_a_parent_component_is_refused_and_nothing_lands_above_the_extraction() {
    let planted = Planted::new();
    let blob = planted.blob(b"planted\n");
    let third = planted.tree(&[(FILE, b"planted", &blob)]);
    let second = planted.tree(&[(TREE, b"..", &third)]);
    let first = planted.tree(&[(TREE, b"..", &second)]);
    let refused = planted.extracted(&[(TREE, b"..", &first)]);
    assert_eq!(refused, Err(unplain("crates/kestrike/../../../planted")));
    assert_eq!(names(&planted.above()), ["before"]);
    assert!(names(&planted.before()).is_empty());
}

/// Each row's name reaches a place under the library's directory by another spelling than its
/// plain components, so two listed names could share one place.
#[test]
fn a_name_with_an_empty_or_a_dot_component_is_refused_and_nothing_is_written() {
    let rows: [(&str, &[u8], &str); 3] = [
        (TREE, b".", "crates/kestrike/./planted"),
        (FILE, b"a//planted", "crates/kestrike/a//planted"),
        (FILE, b"/planted", "crates/kestrike//planted"),
    ];
    for (mode, name, listed) in rows {
        let planted = Planted::new();
        let blob = planted.blob(b"planted\n");
        let inner = planted.tree(&[(FILE, b"planted", &blob)]);
        let id = if mode == TREE { &inner } else { &blob };
        let refused = planted.extracted(&[(mode, name, id)]);
        assert_eq!(refused, Err(unplain(listed)));
        assert!(names(&planted.before()).is_empty(), "{listed}");
    }
}

#[test]
fn components_takes_plain_names_under_the_library_alone() {
    let (parents, last) = components(b"crates/kestrike/src/lib.rs").expect("a plain name");
    assert_eq!(parents, ["crates", "kestrike", "src"]);
    assert_eq!(last, "lib.rs");
    let (parents, last) = components(b"crates/kestrike/\xff").expect("a name outside UTF-8");
    assert_eq!((parents.len(), last), (2, OsStr::from_bytes(b"\xff")));
    let refused: [&[u8]; 12] = [
        b"/crates/kestrike/lib.rs",
        b"/etc/passwd",
        b"crates/kestrike",
        b"crates/kestrike/",
        b"crates/kestrike/src/",
        b"crates/kestrike//lib.rs",
        b"crates/kestrike/./lib.rs",
        b"crates/kestrike/..",
        b"crates/kestrike/../kestrike/lib.rs",
        b"crates/kestrike/src/a\0b",
        b"crates/kestrikes/lib.rs",
        b"lib.rs",
    ];
    for name in refused {
        assert!(components(name).is_err(), "{}", name.escape_ascii());
    }
}

#[test]
fn a_name_listed_twice_is_refused_and_the_first_entry_keeps_its_bytes() {
    let planted = Planted::new();
    let (first, second) = (planted.blob(b"first\n"), planted.blob(b"second\n"));
    let refused = planted
        .extracted(&[(FILE, b"held", &first), (FILE, b"held", &second)])
        .expect_err("the second entry is refused");
    let placed = planted.placed("crates/kestrike/held");
    assert!(
        refused.starts_with(&format!("{}: ", placed.display())),
        "{refused}"
    );
    assert_eq!(planted.read("crates/kestrike/held"), b"first\n");
}

/// The link `taken` names the file `kept` beside it, and a regular entry is listed at the link's
/// own name: a write to that name by its path would follow the link and replace the bytes of `kept`.
#[test]
fn a_file_listed_at_the_name_of_a_placed_link_is_refused_and_writes_nothing_through_it() {
    let planted = Planted::new();
    let (kept, link) = (planted.blob(b"kept\n"), planted.blob(b"kept"));
    let written = planted.blob(b"written\n");
    let sources = planted.tree(&[
        (FILE, b"kept", &kept),
        (LINK, b"taken", &link),
        (FILE, b"taken", &written),
    ]);
    let refused = planted
        .extracted(&[(TREE, b"src", &sources)])
        .expect_err("the entry at the link's name is refused");
    let placed = planted.placed(&format!("{SOURCES}/taken"));
    assert!(
        refused.starts_with(&format!("{}: ", placed.display())),
        "{refused}"
    );
    assert_eq!(planted.read(&format!("{SOURCES}/kept")), b"kept\n");
    assert_eq!(
        planted.target(&format!("{SOURCES}/taken")),
        Path::new("kept")
    );
}

/// The link `src/through` names the directory `held` of the tree, and a tree entry is listed at the
/// link's own name: a directory lookup of that name by its path would follow the link, and the file
/// below it would land in `held`.
#[test]
fn an_entry_below_the_name_of_a_placed_link_is_refused_and_lands_nowhere() {
    let planted = Planted::new();
    let (kept, link) = (planted.blob(b"kept\n"), planted.blob(b"../held"));
    let written = planted.blob(b"written\n");
    let held = planted.tree(&[(FILE, b"kept", &kept)]);
    let below = planted.tree(&[(FILE, b"written", &written)]);
    let sources = planted.tree(&[(LINK, b"through", &link), (TREE, b"through", &below)]);
    let refused = planted
        .extracted(&[(TREE, b"held", &held), (TREE, b"src", &sources)])
        .expect_err("the entry below the link's name is refused");
    let placed = planted.placed(&format!("{SOURCES}/through/written"));
    assert!(
        refused.starts_with(&format!("{}: ", placed.display())),
        "{refused}"
    );
    assert_eq!(names(&planted.placed("crates/kestrike/held")), ["kept"]);
    assert_eq!(names(&planted.placed(SOURCES)), ["through"]);
}

/// By its text each row's second link stays in the tree: `crates/kestrike/src/<first>/../../outside`
/// is `crates/kestrike/outside`. On disk the first link is the tree's `crates` directory, so the
/// second link names `outside` beside the extraction's directory. For the second row, the sorted
/// tree lists the link that leaves ahead of the link it passes through.
#[test]
fn a_link_that_leaves_the_extraction_through_another_link_is_refused() {
    let rows: [(&[u8], &[u8], &str); 2] = [
        (
            b"a",
            b"b",
            "'crates/kestrike/src/b' is a link to 'a/../../outside'",
        ),
        (
            b"z",
            b"y",
            "'crates/kestrike/src/y' is a link to 'z/../../outside'",
        ),
    ];
    for (through, leaving, named) in rows {
        let planted = Planted::new();
        let up = planted.blob(b"../..");
        let mut target = through.to_vec();
        target.extend_from_slice(b"/../../outside");
        let out = planted.blob(&target);
        let mut links = [(LINK, through, up.as_str()), (LINK, leaving, out.as_str())];
        links.sort_by_key(|(_, name, _)| *name);
        let sources = planted.tree(&links);
        let refused = planted.extracted(&[(TREE, b"src", &sources)]);
        let reason = format!("{named}, which resolves outside the extraction's directory");
        assert_eq!(refused, Err(reason));
        assert_eq!(names(&planted.above()), ["before"]);
    }
}

#[test]
fn a_link_under_the_sources_whose_text_leaves_the_extraction_is_refused_and_is_not_placed() {
    let rows = ["/proc/self/environ", "../../../../outside", "../../../.."];
    for target in rows {
        let planted = Planted::new();
        let link = planted.blob(target.as_bytes());
        let sources = planted.tree(&[(LINK, b"leaving", &link)]);
        let refused = planted.extracted(&[(TREE, b"src", &sources)]);
        let reason = format!(
            "'crates/kestrike/src/leaving' is a link to '{target}', outside the extraction's directory"
        );
        assert_eq!(refused, Err(reason));
        assert!(names(&planted.placed(SOURCES)).is_empty(), "{target}");
    }
}

#[test]
fn names_that_differ_in_bytes_outside_utf_8_land_as_two_files() {
    let planted = Planted::new();
    let (one, two) = (planted.blob(b"one\n"), planted.blob(b"two\n"));
    let extracted = planted.extracted(&[(FILE, b"\xfe", &one), (FILE, b"\xff", &two)]);
    assert_eq!(extracted, Ok(()));
    let library = planted.placed("crates/kestrike");
    let held = |name: &[u8]| fs::read(library.join(OsStr::from_bytes(name))).ok();
    assert_eq!(names(&library).len(), 2);
    assert_eq!(held(b"\xfe").as_deref(), Some(&b"one\n"[..]));
    assert_eq!(held(b"\xff").as_deref(), Some(&b"two\n"[..]));
}

#[test]
fn a_tree_lands_with_its_files_and_with_the_links_under_its_sources_that_stay_inside() {
    let planted = Planted::new();
    let (manifest, root) = (planted.blob(b"[package]\n"), planted.blob(b"mod a;\n"));
    let (empty, binary) = (planted.blob(b""), planted.blob(b"\0\xff\n\0"));
    let link = |target: &[u8]| planted.blob(target);
    let (beside, up) = (link(b"lib.rs"), link(b"../lib.rs"));
    let (absent, looped) = (link(b"absent.rs"), link(b"looped"));
    let dotted = link(b"../../../..dotted");
    let elsewhere = link(b"/proc/self/environ");
    let module = planted.tree(&[(FILE, b"mod.rs", &empty), (LINK, b"up", &up)]);
    let sources = planted.tree(&[
        (TREE, b"a", &module),
        (LINK, b"absent", &absent),
        (LINK, b"beside", &beside),
        (LINK, b"dotted", &dotted),
        (FILE, b"lib.rs", &root),
        (LINK, b"looped", &looped),
    ]);
    let tests = planted.tree(&[
        (FILE, b"data.bin", &binary),
        (LINK, b"elsewhere", &elsewhere),
    ]);
    let extracted = planted.extracted(&[
        (FILE, b"Cargo.toml", &manifest),
        (TREE, b"src", &sources),
        (TREE, b"tests", &tests),
        ("160000", b"vendored", &manifest),
    ]);
    assert_eq!(extracted, Ok(()));
    assert_eq!(names(&planted.before()), ["crates"]);
    assert_eq!(names(&planted.placed("crates")), ["kestrike"]);
    let library = planted.placed("crates/kestrike");
    assert_eq!(names(&library), ["Cargo.toml", "src", "tests"]);
    assert_eq!(planted.read("crates/kestrike/Cargo.toml"), b"[package]\n");
    let listed = ["a", "absent", "beside", "dotted", "lib.rs", "looped"];
    assert_eq!(names(&library.join("src")), listed);
    assert_eq!(names(&library.join("src/a")), ["mod.rs", "up"]);
    assert_eq!(planted.read(&format!("{SOURCES}/a/mod.rs")), b"");
    assert_eq!(planted.read(&format!("{SOURCES}/a/up")), b"mod a;\n");
    assert_eq!(planted.read(&format!("{SOURCES}/beside")), b"mod a;\n");
    for (name, target) in [
        ("a/up", "../lib.rs"),
        ("absent", "absent.rs"),
        ("beside", "lib.rs"),
        ("dotted", "../../../..dotted"),
        ("looped", "looped"),
    ] {
        let placed = planted.target(&format!("{SOURCES}/{name}"));
        assert_eq!(placed, Path::new(target), "{name}");
    }
    assert_eq!(names(&library.join("tests")), ["data.bin"]);
    assert_eq!(
        planted.read("crates/kestrike/tests/data.bin"),
        b"\0\xff\n\0"
    );
}

/// The test removes the listed blob's object file, so `git cat-file --batch` reports the ID as
/// missing and the entry has no bytes to place.
#[test]
fn a_listed_blob_that_git_cannot_give_ends_the_extraction() {
    let planted = Planted::new();
    let (kept, lost) = (planted.blob(b"kept\n"), planted.blob(b"lost\n"));
    let commit = planted.commit(&[(FILE, b"a", &lost), (FILE, b"b", &kept)]);
    let (fan, rest) = lost.split_at(2);
    let object = planted.top().join(".git/objects").join(fan).join(rest);
    fs::remove_file(object).expect("the blob's object file goes");
    let refused = materialize(&planted.top(), &commit, &planted.before());
    assert_eq!(
        refused,
        Err(format!("git cat-file --batch holds no blob {lost}"))
    );
    assert!(names(&planted.before()).is_empty());
}

/// The repository holds a replacement ref for the commit's library tree and one for the blob that
/// tree lists. A listing that followed the first would place the other tree's entry, and a blob
/// read that followed the second would place the other blob's bytes.
#[test]
fn a_replacement_ref_changes_neither_the_listing_nor_a_blob_of_the_extraction() {
    let planted = Planted::new();
    let (own, other) = (planted.blob(b"own\n"), planted.blob(b"other\n"));
    let commit = planted.commit(&[(FILE, b"kept", &own)]);
    let library = planted.tree(&[(FILE, b"kept", &own)]);
    let swapped = planted.tree(&[(FILE, b"swapped", &other)]);
    planted.git(&["replace", &library, &swapped], b"");
    planted.git(&["replace", &own, &other], b"");
    let extracted = materialize(&planted.top(), &commit, &planted.before());
    assert_eq!(extracted, Ok(()));
    assert_eq!(names(&planted.placed("crates/kestrike")), ["kept"]);
    assert_eq!(planted.read("crates/kestrike/kept"), b"own\n");
}

/// Git holds no object for the first commit id, so `git ls-tree` fails and the extraction has no
/// base tree to judge by. The control arm lists a commit whose tree holds no `crates/kestrike`:
/// Git prints an empty listing with exit 0, which is an empty base.
#[test]
fn a_listing_that_git_refuses_ends_the_extraction_and_an_empty_listing_is_an_empty_base() {
    let planted = Planted::new();
    let refused = materialize(&planted.top(), &"0".repeat(40), &planted.before())
        .expect_err("the listing of a commit Git does not hold is refused");
    assert!(
        refused.starts_with("git ls-tree -r -z --full-tree 0000"),
        "{refused}"
    );
    assert!(names(&planted.before()).is_empty());
    let blob = planted.blob(b"elsewhere\n");
    let root = planted.tree(&[(FILE, b"elsewhere", &blob)]);
    let message = ["commit-tree", &root, "-m", "a tree without the library"];
    let commit = planted.git(&message, b"");
    let extracted = materialize(&planted.top(), &commit, &planted.before());
    assert_eq!(extracted, Ok(()));
    assert!(names(&planted.before()).is_empty());
}
