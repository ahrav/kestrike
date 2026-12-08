use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use super::{EVIDENCE_BOUND, Files, LEDGER_BOUND, load};
use crate::json::Text;

fn scratch() -> PathBuf {
    crate::temp_dir::make_temp_dir("chaos-contract-reads-tests-", &std::env::temp_dir())
        .expect("a scratch directory")
}

#[test]
fn files_answer_a_second_ask_from_the_first_read() {
    let directory = scratch();
    let path = directory.join("file");
    fs::write(&path, b"one").expect("a scratch file");
    let mut files = Files::new();
    let first = files.sha256_file(&path).expect("a digest");
    fs::write(&path, b"two").expect("the file changes");
    assert_eq!(files.sha256_file(&path).expect("a digest"), first);
    assert_eq!(
        files.blob_id(&path, &Text::new()).expect("an id"),
        crate::red_green::tree::blob_id::<sha1::Sha1>(b"one")
    );
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

#[test]
fn files_read_a_link_as_its_target_text_and_give_it_no_file_digest() {
    let directory = scratch();
    fs::write(directory.join("target"), b"{}").expect("a scratch file");
    let link = directory.join("link");
    symlink("target", &link).expect("a link");
    let mut files = Files::new();
    assert_eq!(files.sha256_file(&link).expect("no refusal"), None);
    assert_eq!(files.tree_mode(&link).expect("no refusal"), "120000");
    assert_eq!(files.read_object(&link).expect("no refusal"), None);
    assert_eq!(
        files.blob_id(&link, &Text::new()).expect("an id"),
        crate::red_green::tree::blob_id::<sha1::Sha1>(b"target")
    );
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

#[test]
fn a_file_past_its_bound_ends_the_check() {
    let directory = scratch();
    let evidence = directory.join("evidence");
    fs::File::create(&evidence)
        .and_then(|file| file.set_len(EVIDENCE_BOUND + 1))
        .expect("a sparse file one byte past the evidence bound");
    let refused = Files::new()
        .sha256_file(&evidence)
        .expect_err("past the bound");
    assert!(
        refused
            .line()
            .to_string()
            .ends_with(&format!("evidence holds more than {EVIDENCE_BOUND} bytes"))
    );
    let ledger = directory.join("ledger");
    fs::File::create(&ledger)
        .and_then(|file| file.set_len(LEDGER_BOUND + 1))
        .expect("a sparse file one byte past the ledger bound");
    let refused =
        load(&Text::from(ledger.to_str().expect("a UTF-8 path"))).expect_err("past the bound");
    assert!(
        refused
            .line()
            .to_string()
            .ends_with(&format!("ledger holds more than {LEDGER_BOUND} bytes"))
    );
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

#[test]
fn a_path_with_a_nul_ends_the_check_and_reads_as_no_object() {
    let path = PathBuf::from("a\0b");
    let mut files = Files::new();
    assert_eq!(
        files
            .tree_mode(&path)
            .expect_err("a NUL")
            .line()
            .to_string(),
        "validate_contract: the check itself failed and decided nothing: ValueError: embedded null byte"
    );
    assert_eq!(files.read_object(&path).expect("no refusal"), None);
}
