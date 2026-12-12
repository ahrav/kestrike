use std::fs;
use std::path::Path;

use super::{Blobs, blob_id, blobs, sourced, whole};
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

fn held(entries: &[(&str, &str, &[u8])]) -> Blobs {
    entries
        .iter()
        .map(|(path, mode, bytes)| ((*path).to_owned(), ((*mode).to_owned(), id(bytes))))
        .collect()
}

fn write(tree: &Path, path: &str, bytes: &[u8]) {
    let at = tree.join(path);
    fs::create_dir_all(at.parent().expect("the path has a parent")).expect("made");
    fs::write(at, bytes).expect("written");
}

fn compared(tree: &Path, held: &Blobs) -> Result<(), String> {
    whole(tree, &Text::from(COMMIT), held)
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

/// The listing is read whole and strictly: a cut record, a record of another form, a short id
/// and a second record of one path each refuse it.
#[test]
fn a_tree_listing_is_read_strictly() {
    let one = id(b"x");
    let record = format!("100644 blob {one}\t{RUN}\0");
    let read = blobs(&record).expect("one record is read");
    assert_eq!(read.get(RUN), Some(&("100644".to_owned(), one.clone())));
    assert_eq!(blobs(""), Ok(Blobs::new()));
    for listing in [
        format!("100644 blob {one}\t{RUN}"),
        format!("100644 blob {one} {RUN}\0"),
        format!("100644 {one}\t{RUN}\0"),
        format!("100644 blob {}\t{RUN}\0", &one[..39]),
        format!("100644 blob {one}\t\0"),
        format!("{record}{record}"),
    ] {
        assert_eq!(
            blobs(&listing),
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
    fs::create_dir(tree.join("chaos/receipts/empty")).expect("made");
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

    let module = held(&[(LEDGER, "160000", b"")]);
    assert_eq!(
        compared(&tree, &module),
        Err(format!(
            "{LEDGER}: the commit's entry has mode 160000, no file's"
        ))
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// The receipt directory stands in the worktree as a directory, or the comparison refuses ahead
/// of every blob: where the worktree lacks it, where `chaos/` is absent, where a file stands in
/// its place, and where the commit holds no receipt and the worktree no directory.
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
    let judged = |held: &Blobs| sourced(&tree, &Text::from(COMMIT), held, &names);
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
    let below = held(&[("Cargo.lock/x", "100644", b"x")]);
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
