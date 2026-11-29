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
fn an_interrupted_metadata_read_of_the_mappings_file_is_tried_again() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    let line = b"nvme.volume=vol-0123456789abcdef0\n";
    fs::write(&path, line).expect("the mappings file is written");
    for (errno, read) in [(libc::EINTR, true), (libc::EIO, false)] {
        let mut asked = 0;
        let twice = |file: &fs::File| {
            asked += 1;
            if asked <= 2 {
                return Err(io::Error::from_raw_os_error(errno));
            }
            file.metadata()
        };
        let got = read_closing(&path, twice, close).map_err(|error| error.to_string());
        if read {
            assert_eq!(got, Ok(line.to_vec()));
            assert_eq!(asked, 3, "the third metadata read is the answer");
        } else {
            assert_eq!(got, Err("[Errno 5] Input/output error".to_owned()));
            assert_eq!(asked, 1, "another error ends the read");
        }
    }
    let mut asked = 0;
    let once = |file: &fs::File| {
        asked += 1;
        if asked == 1 {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        file.metadata()
    };
    let refused = read_closing(&path, once, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    assert_eq!(asked, 2);
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

#[test]
fn a_failed_close_of_the_mappings_file_takes_the_place_of_its_read() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, b"nvme.volume=vol-0123456789abcdef0\n").expect("the mappings file is written");
    let refused = read_closing(&path, fs::File::metadata, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    let read = read_closing(&path, fs::File::metadata, close).expect("the close succeeds");
    assert_eq!(read, b"nvme.volume=vol-0123456789abcdef0\n");
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

#[test]
fn a_failed_close_takes_the_place_of_a_refused_file_type() {
    let scratch = scratch();
    let refused = read_closing(&scratch, fs::File::metadata, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    let directory = read_closing(&scratch, fs::File::metadata, close)
        .expect_err("a directory is no regular file");
    assert!(
        directory.to_string().contains("not a regular file"),
        "{directory}"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}
