use std::fs;
use std::io;
use std::path::PathBuf;

use super::read_closing;
use crate::fixtures::close;

fn scratch() -> PathBuf {
    let parent = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    crate::temp_dir::make_temp_dir("fis-mappings-tests-", &parent).expect("a scratch directory")
}

fn failing(file: fs::File) -> io::Result<()> {
    close(file)?;
    Err(io::Error::from_raw_os_error(libc::EIO))
}

#[test]
fn a_failed_close_of_the_mappings_file_takes_the_place_of_its_read() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, b"nvme.volume=vol-0123456789abcdef0\n").expect("the mappings file is written");
    let refused = read_closing(&path, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    let read = read_closing(&path, close).expect("the close succeeds");
    assert_eq!(read, b"nvme.volume=vol-0123456789abcdef0\n");
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

#[test]
fn a_failed_close_takes_the_place_of_a_refused_file_type() {
    let scratch = scratch();
    let refused = read_closing(&scratch, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    let directory = read_closing(&scratch, close).expect_err("a directory is no regular file");
    assert!(
        directory.to_string().contains("not a regular file"),
        "{directory}"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}
