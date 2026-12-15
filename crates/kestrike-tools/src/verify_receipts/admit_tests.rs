//! A sparse catalog keeps the scratch directory small at both `READ_LIMIT` and `READ_LIMIT + 1`.

use std::fs::{self, File};

use super::{CATALOG, read_catalog};
use crate::paths::tests::Scratch;
use crate::verify_receipts::shared::READ_LIMIT;

#[cfg(target_os = "linux")]
#[test]
fn a_catalog_over_the_read_limit_is_a_crash_and_one_at_the_limit_is_read() {
    let scratch = Scratch::new("verify-receipts-admit");
    let path = scratch.0.join(CATALOG);
    fs::create_dir_all(path.parent().expect("the catalog stands in a directory"))
        .expect("the directory is made");
    let file = File::create_new(&path).expect("the catalog is new");
    let longest = usize::try_from(READ_LIMIT + 1).expect("the limit is a length");
    crate::fixtures::fits(longest).expect("RLIMIT_FSIZE admits a file one byte over the limit");
    let sentence = || {
        read_catalog(&scratch.0)
            .expect_err("a catalog of NUL bytes is no JSON")
            .to_string()
    };
    let shown = path.display();
    file.set_len(READ_LIMIT).expect("the catalog grows");
    assert_eq!(
        sentence(),
        format!("Crash: unreadable {shown}: expected a value at byte 0")
    );
    file.set_len(READ_LIMIT + 1).expect("the catalog grows");
    assert_eq!(
        sentence(),
        format!("Crash: unreadable {shown}: {shown}: it holds more than {READ_LIMIT} bytes")
    );
}
