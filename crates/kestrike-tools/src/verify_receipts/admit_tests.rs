//! A sparse catalog keeps the scratch directory small at both `READ_LIMIT` and `READ_LIMIT + 1`.

use std::ffi::CString;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{CATALOG, read_catalog};
use crate::json;
use crate::paths::tests::Scratch;
use crate::verify_receipts::shared::READ_LIMIT;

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

#[test]
fn a_fifo_at_the_catalog_s_path_is_refused_with_no_wait_for_a_writer() {
    let scratch = Scratch::new("verify-receipts-admit-fifo");
    let path = scratch.0.join(CATALOG);
    fs::create_dir_all(path.parent().expect("the catalog stands in a directory"))
        .expect("the directory is made");
    let name = CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that lives for the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (answer, answered) = mpsc::channel();
    let top = scratch.0.clone();
    thread::spawn(move || {
        let read = read_catalog(&top)
            .map(|catalog| json::line(&catalog))
            .map_err(|fault| fault.to_string());
        answer.send(read).ok();
    });
    let read = answered.recv_timeout(Duration::from_secs(20));
    if read.is_err() {
        // A writer's open ends the wait of a reader that blocks in its own open.
        File::options().write(true).open(&path).ok();
    }
    let shown = path.display();
    assert_eq!(
        read.expect("the read waits for no writer"),
        Err(format!(
            "Crash: unreadable {shown}: {shown}: it is no regular file"
        ))
    );
}
