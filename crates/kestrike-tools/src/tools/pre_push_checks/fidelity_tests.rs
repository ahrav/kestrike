use std::fs;
use std::path::Path;

use super::{Held, TREE, blob_id, copied, entries, sourced, unread, whole};
use crate::text::Text;

const COMMIT: &str = "1111111111111111111111111111111111111111";
const ROW: &str = "chaos/receipts/fences/row.json";
const RUN: &str = "chaos/runs/run/run.json";
const LEDGER: &str = "chaos/ledger.json";
const PROJECT: &str = "chaos/project.yaml";
const LOCK: &str = "Cargo.lock";
const SOURCE: &str = "crates/kestrike-tools/src/chaos_judges/mod.rs";

fn id(bytes: &[u8]) -> String {
    blob_id(bytes, COMMIT)
}

/// `flat` is a listing without trees: each entry of `entries` at its mode, with its bytes' id.
fn flat(entries: &[(&str, &str, &[u8])]) -> Held {
    entries
        .iter()
        .map(|(path, mode, bytes)| ((*path).to_owned(), ((*mode).to_owned(), id(bytes))))
        .collect()
}

/// `held` is a listing with trees, as `git ls-tree -r -t` gives one: each entry of `entries`,
/// and a tree at each directory above one.
fn held(entries: &[(&str, &str, &[u8])]) -> Held {
    let mut held = flat(entries);
    for (path, _, _) in entries {
        let mut above = *path;
        while let Some((directory, _)) = above.rsplit_once('/') {
            held.insert(directory.to_owned(), (TREE.to_owned(), id(b"tree")));
            above = directory;
        }
    }
    held
}

fn write(tree: &Path, path: &str, bytes: &[u8]) {
    let at = tree.join(path);
    fs::create_dir_all(at.parent().expect("the path has a parent")).expect("made");
    fs::write(at, bytes).expect("written");
}

fn compared(tree: &Path, held: &Held) -> Result<(), String> {
    whole(tree, &Text::from(COMMIT), held).map(drop)
}

fn link(tree: &Path, target: &str, path: &str) {
    std::os::unix::fs::symlink(target, tree.join(path)).expect("linked");
}

fn lacks(path: &str, bytes: &[u8]) -> Result<(), String> {
    Err(format!(
        "the checkout lacks {path}, and the commit 111111111111 holds blob {} there",
        id(bytes)
    ))
}

fn extra(path: &str) -> Result<(), String> {
    Err(format!(
        "the checkout holds {path}, and the commit 111111111111 holds no blob there"
    ))
}

fn linked(path: &str) -> Result<(), String> {
    Err(format!(
        "{path} is a symbolic link, and the replay reads its inputs through none"
    ))
}

fn unlisted(found: &str) -> Result<(), String> {
    Err(format!(
        "the checkout holds {found} at chaos/receipts, and the replay reads a tree without that \
         directory as a tree without receipts"
    ))
}

/// A blob's id is Git's: the empty blob and a short text under SHA-1, and the empty blob under
/// SHA-256.
#[test]
fn a_blob_s_id_is_the_id_git_gives_its_bytes() {
    assert_eq!(id(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    assert_eq!(id(b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a");
    assert_eq!(
        blob_id(b"", &"1".repeat(64)),
        "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813"
    );
}

/// The listing is read whole and strictly: a tree at a blob's mode, a blob at a tree's mode, a
/// cut record, a record of another form, a short id and a second record of one path each refuse
/// it.
#[test]
fn a_tree_listing_is_read_strictly() {
    let one = id(b"x");
    let record = format!("100644 blob {one}\t{RUN}\0");
    let read = entries(&record).expect("one record is read");
    assert_eq!(read.get(RUN), Some(&("100644".to_owned(), one.clone())));
    assert_eq!(entries(""), Ok(Held::new()));
    let directory = format!("040000 tree {one}\tchaos/runs\0");
    let read = entries(&directory).expect("a tree's record is read");
    assert_eq!(
        read.get("chaos/runs"),
        Some(&(TREE.to_owned(), one.clone()))
    );
    for listing in [
        format!("040000 blob {one}\t{RUN}\0"),
        format!("100644 tree {one}\t{RUN}\0"),
        format!("100644 blob {one}\t{RUN}"),
        format!("100644 blob {one} {RUN}\0"),
        format!("100644 {one}\t{RUN}\0"),
        format!("100644 blob {}\t{RUN}\0", &one[..39]),
        format!("100644 blob {one}\t\0"),
        format!("{record}{record}"),
    ] {
        assert_eq!(
            entries(&listing),
            Err(format!("unexpected git ls-tree listing {listing:?}")),
        );
    }
}

/// The blobs of a commit's `chaos/`: the ledger, the project file, a receipt and a run's record.
const COMMITTED: [(&str, &str, &[u8]); 4] = [
    (LEDGER, "100644", b"{}\n"),
    (PROJECT, "100644", b"out_of_scope:\n  - p\n"),
    (ROW, "100644", b"row\n"),
    (RUN, "100755", b"run\n"),
];

/// `filled` writes each blob of [`COMMITTED`] to the worktree `tree`.
fn filled(tree: &Path) {
    for (path, _, bytes) in COMMITTED {
        write(tree, path, bytes);
    }
}

fn scratch() -> std::path::PathBuf {
    crate::temp_dir::make_temp_dir("fidelity-", &std::env::temp_dir())
        .expect("the scratch directory is made")
}

/// A worktree matches its commit only with every blob of `chaos/` in place with its bytes and
/// no further file there. A sparse omission of the project file or of a run's record, changed
/// bytes, a file the commit lacks, and a commit entry that is no file each refuse.
#[test]
fn the_whole_of_chaos_matches_its_commit_blob_for_blob() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let commit = held(&COMMITTED);
    filled(&tree);
    assert_eq!(compared(&tree, &commit), Ok(()));

    for (path, _, bytes) in [COMMITTED[1], COMMITTED[3]] {
        fs::remove_file(tree.join(path)).expect("removed");
        assert_eq!(compared(&tree, &commit), lacks(path, bytes));
        write(&tree, path, b"other\n");
        assert_eq!(
            compared(&tree, &commit),
            Err(format!(
                "the checkout's {path} hashes to blob {}, and the commit 111111111111 holds \
                 blob {} there",
                id(b"other\n"),
                id(bytes)
            ))
        );
        write(&tree, path, bytes);
    }
    for more in ["chaos/survey.md", "chaos/receipts/fences/more.json"] {
        write(&tree, more, b"{}\n");
        assert_eq!(compared(&tree, &commit), extra(more));
        fs::remove_file(tree.join(more)).expect("removed");
    }
    assert_eq!(compared(&tree, &commit), Ok(()));

    let module = held(&[
        (LEDGER, "160000", b""),
        COMMITTED[1],
        COMMITTED[2],
        COMMITTED[3],
    ]);
    assert_eq!(
        compared(&tree, &module),
        Err(format!(
            "{LEDGER}: the commit's entry has mode 160000, no file's"
        ))
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// The receipt directory stands in the worktree and in the commit as a directory, or the
/// comparison refuses ahead of every blob: where the worktree lacks it, where `chaos/` is
/// absent, where a file stands in its place, where the commit holds no receipt and the worktree
/// no directory, where the worktree alone holds the directory, empty or with a receipt, and
/// where the commit holds a file at its path.
#[test]
fn an_absent_receipt_directory_refuses() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let commit = held(&COMMITTED);
    let bare = held(&[COMMITTED[0], COMMITTED[1], COMMITTED[3]]);
    filled(&tree);
    fs::remove_dir_all(tree.join("chaos/receipts")).expect("removed");
    assert_eq!(compared(&tree, &commit), unlisted("no entry"));
    assert_eq!(compared(&tree, &bare), unlisted("no entry"));
    fs::write(tree.join("chaos/receipts"), b"").expect("written");
    assert_eq!(
        compared(&tree, &commit),
        unlisted("another entry than a directory")
    );
    fs::remove_dir_all(tree.join("chaos")).expect("removed");
    assert_eq!(compared(&tree, &commit), unlisted("no entry"));
    fs::create_dir_all(tree.join("chaos/receipts")).expect("made");
    assert_eq!(compared(&tree, &commit), lacks(LEDGER, b"{}\n"));

    let alone = |found: &str| {
        Err(format!(
            "the commit 111111111111 holds {found} at chaos/receipts, and the checkout a \
             directory; the replay reads receipts only from a directory its commit holds"
        ))
    };
    filled(&tree);
    fs::remove_dir_all(tree.join("chaos/receipts")).expect("removed");
    fs::create_dir(tree.join("chaos/receipts")).expect("made");
    assert_eq!(compared(&tree, &bare), alone("no entry"));
    write(&tree, ROW, b"row\n");
    assert_eq!(compared(&tree, &bare), alone("no entry"));
    let mut as_file = COMMITTED.to_vec();
    as_file[2] = ("chaos/receipts", "100644", b"row\n");
    assert_eq!(
        compared(&tree, &held(&as_file)),
        alone("another entry than a directory")
    );
    assert_eq!(compared(&tree, &commit), Ok(()));
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// The directories of `chaos/` are those of the commit's tree. A directory the commit lacks
/// refuses with no entry below it, wherever it stands, and with a further empty directory below
/// it; a tree of the commit refuses where the worktree holds no entry or a file at its path;
/// and a blob of the commit refuses where the worktree holds a directory at its path.
#[test]
fn the_directories_of_chaos_are_those_of_the_commit() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let commit = held(&COMMITTED);
    filled(&tree);
    let more = |path: &str| {
        Err(format!(
            "the checkout holds the directory {path}, and the commit 111111111111 holds none \
             there"
        ))
    };
    for empty in [
        "chaos/empty",
        "chaos/receipts/empty",
        "chaos/runs/run/empty",
    ] {
        fs::create_dir(tree.join(empty)).expect("made");
        assert_eq!(compared(&tree, &commit), more(empty));
        fs::create_dir(tree.join(empty).join("below")).expect("made");
        assert_eq!(compared(&tree, &commit), more(empty));
        fs::remove_dir_all(tree.join(empty)).expect("removed");
    }
    assert_eq!(compared(&tree, &commit), Ok(()));

    let mut with_tree = commit.clone();
    with_tree.insert("chaos/loop".to_owned(), (TREE.to_owned(), id(b"tree")));
    let fewer = Err(
        "the checkout holds no directory at chaos/loop, and the commit 111111111111 holds one \
         there"
            .to_owned(),
    );
    assert_eq!(compared(&tree, &with_tree), fewer);
    write(&tree, "chaos/loop", b"");
    assert_eq!(compared(&tree, &with_tree), fewer);
    fs::remove_file(tree.join("chaos/loop")).expect("removed");
    fs::create_dir(tree.join("chaos/loop")).expect("made");
    assert_eq!(compared(&tree, &with_tree), Ok(()));
    fs::remove_dir(tree.join("chaos/loop")).expect("removed");

    fs::remove_file(tree.join(LEDGER)).expect("removed");
    fs::create_dir(tree.join(LEDGER)).expect("made");
    assert_eq!(
        compared(&tree, &commit),
        Err(format!("{LEDGER}: the checkout's entry is no regular file"))
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// A receipt the replay judges names its run's evidence below `chaos/`. A run id that starts
/// with a slash or holds a part `..` refuses the comparison, in a receipt the commit holds byte
/// for byte. A run id of plain parts passes, and so do a receipt of `fences`, a file of another
/// name than `.json`, a receipt of no JSON and a receipt without a run id, for which the replay
/// starts no judge.
#[test]
fn a_receipt_whose_evidence_lies_outside_chaos_refuses() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let judged = "chaos/receipts/run/row.json";
    let receipt =
        |run_id: &str| format!("{{\"key\": {{}}, \"run\": {{\"run_id\": \"{run_id}\"}}}}\n");
    let over = |path: &str, text: &str| {
        let mut committed = COMMITTED.to_vec();
        committed.push((path, "100644", text.as_bytes()));
        filled(&tree);
        write(&tree, path, text.as_bytes());
        let result = compared(&tree, &held(&committed));
        fs::remove_dir_all(&tree).expect("removed");
        result
    };
    for run_id in [
        "/etc",
        "//etc",
        "..",
        "../../docs",
        "run/../../../x",
        "a//../b",
    ] {
        assert_eq!(
            over(judged, &receipt(run_id)),
            Err(format!(
                "{judged} names the run '{run_id}', whose evidence lies outside chaos/, and \
                 the replay judges evidence only of the tree it compares"
            )),
        );
    }
    for run_id in ["run", "", "a/b", "..a/b..", "./run", "a/.../b"] {
        assert_eq!(over(judged, &receipt(run_id)), Ok(()), "{run_id}");
    }
    let outside = receipt("/etc");
    for (path, text) in [
        ("chaos/receipts/fences/more.json", outside.as_str()),
        ("chaos/receipts/run/row.txt", outside.as_str()),
        ("chaos/receipts/run/below/row.json", outside.as_str()),
        ("chaos/runs/run/row.json", outside.as_str()),
        (judged, "{\"run\": {\"run_id\": \"/etc\""),
        (judged, "{\"run\": {\"run_id\": 7}}"),
        (judged, "{\"run\": \"/etc\"}"),
        (judged, "[\"/etc\"]"),
    ] {
        assert_eq!(over(path, text), Ok(()), "{path} {text}");
    }
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// A symbolic link in `chaos/` refuses wherever it stands and whatever it names: in a blob's
/// place, as a further entry, as a directory of receipts, as the receipt directory, as `chaos`
/// itself, and as a link the commit holds, which a faithful worktree holds as a link too. The
/// file behind a link is never read as the blob.
#[test]
fn a_link_in_chaos_refuses() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let commit = held(&COMMITTED);
    filled(&tree);
    write(&scratch, "outside/fences/row.json", b"row\n");
    write(&scratch, "outside/row.json", b"row\n");
    let outside = scratch.join("outside");
    let outside = outside.to_str().expect("the scratch path is UTF-8");

    fs::remove_file(tree.join(ROW)).expect("removed");
    link(&tree, &format!("{outside}/row.json"), ROW);
    assert_eq!(compared(&tree, &commit), linked(ROW));
    fs::remove_file(tree.join(ROW)).expect("removed");
    write(&tree, ROW, b"row\n");

    link(&tree, "run", "chaos/runs/link");
    assert_eq!(compared(&tree, &commit), linked("chaos/runs/link"));
    let mut with_link = COMMITTED.to_vec();
    with_link.push(("chaos/runs/link", "120000", b"run"));
    assert_eq!(
        compared(&tree, &held(&with_link)),
        linked("chaos/runs/link")
    );
    fs::remove_file(tree.join("chaos/runs/link")).expect("removed");
    assert_eq!(
        compared(&tree, &held(&with_link)),
        linked("chaos/runs/link")
    );

    fs::remove_dir_all(tree.join("chaos/receipts/fences")).expect("removed");
    link(&tree, &format!("{outside}/fences"), "chaos/receipts/fences");
    assert_eq!(compared(&tree, &commit), linked("chaos/receipts/fences"));
    fs::remove_dir_all(tree.join("chaos/receipts")).expect("removed");
    link(&tree, outside, "chaos/receipts");
    assert_eq!(compared(&tree, &commit), linked("chaos/receipts"));

    fs::remove_dir_all(tree.join("chaos")).expect("removed");
    filled(&scratch.join("behind"));
    link(&tree, "../behind/chaos", "chaos");
    assert_eq!(
        compared(&tree, &commit),
        Err(
            "chaos/receipts: chaos is a symbolic link, and the hook reads, removes and writes a \
             judged source only below directories of the worktree's own"
                .to_owned()
        )
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// Each path of the judges' digest holds the commit's blob, and no entry where the commit holds
/// none. A changed source, a source the worktree lacks, a link at a path, a link above one, an
/// entry the commit lacks and a blob below a path each refuse.
#[test]
fn a_judged_source_matches_the_commit_or_is_absent() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let names = [SOURCE.to_owned(), LOCK.to_owned()];
    let commit = held(&[(SOURCE, "100644", b"j\n")]);
    let judged = |held: &Held| sourced(&tree, &Text::from(COMMIT), held, &names).map(drop);
    write(&tree, SOURCE, b"j\n");
    assert_eq!(judged(&commit), Ok(()));

    write(&tree, LOCK, b"lock\n");
    assert_eq!(judged(&commit), extra(LOCK));
    fs::remove_file(tree.join(LOCK)).expect("removed");
    link(&tree, SOURCE, LOCK);
    assert_eq!(judged(&commit), linked(LOCK));
    let locked = held(&[(SOURCE, "100644", b"j\n"), (LOCK, "100644", b"j\n")]);
    assert_eq!(judged(&locked), linked(LOCK));
    fs::remove_file(tree.join(LOCK)).expect("removed");
    assert_eq!(judged(&locked), lacks(LOCK, b"j\n"));
    let as_link = held(&[(SOURCE, "100644", b"j\n"), (LOCK, "120000", b"x")]);
    assert_eq!(judged(&as_link), linked(LOCK));

    write(&tree, SOURCE, b"other\n");
    assert_eq!(
        judged(&commit),
        Err(format!(
            "the checkout's {SOURCE} hashes to blob {}, and the commit 111111111111 holds blob \
             {} there",
            id(b"other\n"),
            id(b"j\n")
        ))
    );
    let below = flat(&[("Cargo.lock/x", "100644", b"x")]);
    assert_eq!(
        judged(&below),
        Err(
            "the commit 111111111111 holds Cargo.lock/x below a path the replay reads as a file"
                .to_owned()
        )
    );
    let sources = "crates/kestrike-tools/src/chaos_judges";
    fs::rename(tree.join(sources), scratch.join("moved")).expect("moved");
    link(&tree, "../../../../moved", sources);
    assert_eq!(
        judged(&commit),
        Err(format!(
            "{SOURCE}: {sources} is a symbolic link, and the hook reads, removes and writes a \
             judged source only below directories of the worktree's own"
        ))
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// `sourced` reads the commit's entry at a judged source and at each directory above it by the
/// type Git records. When the judged source is missing from the checkout, `sourced` rejects a
/// commit tree at the source path or a commit link or file at the ancestor's path. It rejects a
/// checkout file at a path where the commit records a source ancestor as a tree. When the
/// commit records the source blob, `sourced` reports a missing checkout ancestor at the source
/// path. Where the commit holds no blob at the source, `sourced` rejects the first directory
/// above the source present in exactly one of the commit and the checkout.
#[test]
fn a_committed_source_is_a_file_below_directories_by_the_types_git_records() {
    let scratch = scratch();
    let tree = scratch.join("tree");
    let sources = "crates/kestrike-tools/src/chaos_judges";
    let names = [SOURCE.to_owned(), LOCK.to_owned()];
    let judged = |held: &Held| sourced(&tree, &Text::from(COMMIT), held, &names).map(drop);
    let tree_at = |path: &str| (path.to_owned(), (TREE.to_owned(), id(b"tree")));
    fs::create_dir_all(&tree).expect("made");

    // The worktree holds neither source, as a checkout of each commit below leaves it.
    let absent = Held::new();
    assert_eq!(judged(&absent), Ok(()));
    let mut empty = held(&[(SOURCE, "100644", b"j\n")]);
    empty.extend([tree_at(SOURCE)]);
    assert_eq!(
        judged(&empty),
        Err(format!(
            "the commit 111111111111 holds a directory at {SOURCE}, a path the replay reads as \
             a file"
        ))
    );
    let above = |mode: &str, found: &str| {
        let mut held = held(&[(sources, mode, b"x")]);
        assert_eq!(
            unread(&held, &names),
            [sources.to_owned()].into(),
            "the listing with trees holds no entry at {sources}"
        );
        held.remove(sources);
        assert_eq!(unread(&held, &names), [sources.to_owned()].into());
        held.insert(sources.to_owned(), (mode.to_owned(), id(b"x")));
        assert_eq!(
            judged(&held),
            Err(format!(
                "the commit 111111111111 holds {found} at {sources}, above {SOURCE}, and the \
                 replay reads a judged source only below directories of its commit"
            ))
        );
    };
    above("120000", "a symbolic link");
    above("100644", "another entry than a directory");
    above("160000", "another entry than a directory");

    // Every directory above the source is a tree of the commit: none is unread, and a
    // directory the checkout lacks refuses through the source's blob alone.
    let whole = held(&[(SOURCE, "100644", b"j\n")]);
    assert_eq!(unread(&whole, &names), [].into());
    assert_eq!(judged(&whole), lacks(SOURCE, b"j\n"));
    let mut directories = whole.clone();
    directories.remove(SOURCE);
    let omitted = |directory: &str| {
        Err(format!(
            "the checkout holds no directory at {directory}, above {SOURCE}, and the commit \
             111111111111 holds one there"
        ))
    };
    assert_eq!(judged(&directories), omitted("crates"));
    fs::create_dir_all(tree.join("crates/kestrike-tools")).expect("made");
    assert_eq!(judged(&directories), omitted("crates/kestrike-tools/src"));
    assert_eq!(
        judged(&absent),
        Err(format!(
            "the checkout holds crates, above {SOURCE}, and the commit 111111111111 holds no \
             entry there"
        ))
    );
    fs::create_dir_all(tree.join(sources)).expect("made");
    assert_eq!(judged(&directories), Ok(()));
    fs::remove_dir(tree.join(sources)).expect("removed");
    write(&tree, sources, b"a file\n");
    assert_eq!(
        judged(&directories),
        Err(format!(
            "the checkout holds another entry than a directory at {sources}, above {SOURCE}, \
             and the commit 111111111111 holds a directory there"
        ))
    );
    fs::remove_file(tree.join(sources)).expect("removed");
    write(&tree, SOURCE, b"j\n");
    assert_eq!(judged(&whole), Ok(()));
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// `inventory` lists each entry below `directory` by its path from `top`, a directory with a
/// trailing slash, in ascending order.
fn inventory(top: &Path, directory: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(directory).expect("the directory lists") {
        let path = entry.expect("the entry reads").path();
        let name = path
            .strip_prefix(top)
            .expect("the entry lies below the top");
        let name = name.to_str().expect("the name is UTF-8").to_owned();
        if path.is_dir() {
            found.push(format!("{name}/"));
            inventory(top, &path, found);
        } else {
            found.push(name);
        }
    }
    found.sort();
}

/// The copy of a comparison holds a directory at each tree of the listings, one without a file
/// below it included, and each compared file with the bytes the comparison hashed, executable
/// where the commit's mode is, and no further entry. A write to the worktree behind the
/// comparison leaves the copy at the commit's bytes. The copy is written exclusively: a file
/// that stands at a path fails the write and keeps its bytes. A path that holds a part other
/// than a plain name is refused ahead of its creation, so no entry is made outside the copy.
#[test]
fn the_copy_holds_the_trees_and_the_bytes_the_comparison_hashed() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = scratch();
    let (tree, copy) = (scratch.join("tree"), scratch.join("copy"));
    let commit = held(&COMMITTED);
    filled(&tree);
    let names = [SOURCE, LOCK, ".cargo/config.toml"].map(str::to_owned);
    let mut digest = held(&[(SOURCE, "100644", b"j\n")]);
    digest.insert(".cargo".to_owned(), (TREE.to_owned(), id(b"tree")));
    write(&tree, SOURCE, b"j\n");
    fs::create_dir(tree.join(".cargo")).expect("made");
    let mut files = whole(&tree, &Text::from(COMMIT), &commit).expect("chaos matches");
    files.extend(sourced(&tree, &Text::from(COMMIT), &digest, &names).expect("sources match"));
    write(&tree, RUN, b"changed\n");
    write(&tree, SOURCE, b"changed\n");

    fs::create_dir(&copy).expect("made");
    let trees = |held: &Held| -> Vec<String> {
        let trees = held.iter().filter(|(_, (mode, _))| mode == TREE);
        trees.map(|(path, _)| path.clone()).collect()
    };
    let listed = [trees(&commit), trees(&digest)].concat();
    copied(&copy, listed.iter().map(String::as_str), &files).expect("the copy is written");
    let mut found = Vec::new();
    inventory(&copy, &copy, &mut found);
    let mut expected: Vec<String> = listed.iter().map(|path| format!("{path}/")).collect();
    expected.extend(COMMITTED.iter().map(|(path, _, _)| (*path).to_owned()));
    expected.push(SOURCE.to_owned());
    expected.sort();
    assert_eq!(found, expected);
    for (path, mode, bytes) in COMMITTED
        .into_iter()
        .chain([(SOURCE, "100644", &b"j\n"[..])])
    {
        assert_eq!(fs::read(copy.join(path)).expect("read"), bytes, "{path}");
        let bits = fs::metadata(copy.join(path)).expect("read").permissions();
        assert_eq!(bits.mode() & 0o100 != 0, mode == "100755", "{path}");
    }

    let again = copied(&copy, std::iter::empty(), &files[..1]);
    let error = again.expect_err("a file of the copy is never replaced");
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists, "{error}");
    assert!(error.to_string().starts_with(&format!("{}: ", files[0].0)));
    assert_eq!(fs::read(copy.join(&files[0].0)).expect("read"), files[0].2);

    for path in ["chaos/../../outside", "../outside", "/outside", ""] {
        let outside = (path.to_owned(), false, b"x".to_vec());
        for written in [
            copied(&copy, std::iter::once(path), &[]),
            copied(&copy, std::iter::empty(), std::slice::from_ref(&outside)),
        ] {
            let error = written.expect_err("a path of other parts than names is refused");
            let expected = format!("{path}: the path holds a part that is no name");
            assert_eq!(error.to_string(), expected);
        }
    }
    assert!(!scratch.join("outside").exists());
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}
