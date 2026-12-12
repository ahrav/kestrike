use std::fs;
use std::path::Path;

use super::{Blobs, blob_id, blobs, matched};
use crate::text::Text;

const COMMIT: &str = "1111111111111111111111111111111111111111";
const ROW: &str = "chaos/receipts/fences/row.json";
const RUN: &str = "chaos/runs/run/run.json";
const LEDGER: &str = "chaos/ledger.json";
const LISTED: [&str; 2] = ["chaos/runs", "chaos/receipts"];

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
    matched(tree, &Text::from(COMMIT), held, &[LEDGER], &LISTED)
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

/// A worktree matches its commit only with every blob's bytes in place and no further entry
/// below the listed directories. A receipt directory the worktree lacks, changed bytes, a link
/// in a file's place, an entry the commit lacks and a blob below the ledger's path each refuse.
#[test]
fn a_worktree_matches_its_commit_only_blob_for_blob() {
    let scratch = crate::temp_dir::make_temp_dir("fidelity-", &std::env::temp_dir())
        .expect("the scratch directory is made");
    let tree = scratch.join("tree");
    let commit = held(&[
        (LEDGER, "100644", b"{}\n"),
        (ROW, "100644", b"row\n"),
        (RUN, "100755", b"run\n"),
        ("chaos/runs/link", "120000", b"run"),
    ]);
    let fill = || {
        write(&tree, LEDGER, b"{}\n");
        write(&tree, ROW, b"row\n");
        write(&tree, RUN, b"run\n");
        std::os::unix::fs::symlink("run", tree.join("chaos/runs/link")).expect("linked");
    };
    let lacks = |path: &str, bytes: &[u8]| {
        Err(format!(
            "the checkout lacks {path}, and the commit 111111111111 holds blob {} there",
            id(bytes)
        ))
    };
    let extra = |path: &str| {
        Err(format!(
            "the checkout holds {path}, and the commit 111111111111 holds no blob there"
        ))
    };
    fill();
    fs::create_dir(tree.join("chaos/receipts/empty")).expect("made");
    assert_eq!(compared(&tree, &commit), Ok(()));

    fs::remove_dir_all(tree.join("chaos/receipts")).expect("removed");
    assert_eq!(compared(&tree, &commit), lacks(ROW, b"row\n"));
    fs::remove_dir_all(tree.join("chaos")).expect("removed");
    assert_eq!(compared(&tree, &commit), lacks(LEDGER, b"{}\n"));

    fill();
    write(&tree, ROW, b"other\n");
    assert_eq!(
        compared(&tree, &commit),
        Err(format!(
            "the checkout's {ROW} hashes to blob {}, and the commit 111111111111 holds blob {} \
             there",
            id(b"other\n"),
            id(b"row\n")
        ))
    );
    fs::remove_file(tree.join(ROW)).expect("removed");
    std::os::unix::fs::symlink(tree.join(RUN), tree.join(ROW)).expect("linked");
    assert_eq!(compared(&tree, &commit), lacks(ROW, b"row\n"));
    fs::remove_file(tree.join(ROW)).expect("removed");
    write(&tree, ROW, b"row\n");

    write(&tree, "chaos/receipts/fences/more.json", b"{}\n");
    assert_eq!(
        compared(&tree, &commit),
        extra("chaos/receipts/fences/more.json")
    );
    fs::remove_file(tree.join("chaos/receipts/fences/more.json")).expect("removed");
    assert_eq!(compared(&tree, &commit), Ok(()));

    let below = held(&[("chaos/ledger.json/x", "100644", b"x")]);
    assert_eq!(
        compared(&tree, &below),
        Err(
            "the commit 111111111111 holds chaos/ledger.json/x below a path the replay reads as \
             a file"
                .to_owned()
        )
    );
    let module = held(&[(LEDGER, "160000", b"")]);
    assert_eq!(
        compared(&tree, &module),
        Err(format!(
            "{LEDGER}: the commit's entry has mode 160000, no file's and no link's"
        ))
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}
