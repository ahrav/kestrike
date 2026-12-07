use std::fs;
use std::os::unix::fs::symlink;

use super::{LOG_BOUND, named, read};
use crate::paths::tests::Scratch;

/// The test waits up to `HANG` for the named-pipe read; a completed read ends the wait at once.
const HANG: std::time::Duration = std::time::Duration::from_secs(120);

#[test]
fn a_rerun_s_record_is_named_from_the_work_directory_with_the_digest_of_its_bytes() {
    let scratch = Scratch::new("log-named");
    let kept = scratch.0.join("proof/artifacts/head-0");
    fs::create_dir_all(kept.join("run-1-local")).expect("the rerun's directory is made");
    fs::write(kept.join("run-1-local/artifact.json"), b"{\"exit\": 0}\n").expect("written");
    let log = named(&scratch.0, &kept).expect("the record is named");
    assert_eq!(
        log.path.to_str(),
        Some("proof/artifacts/head-0/run-1-local/artifact.json")
    );
    assert_eq!(log.sha256, crate::python::hexdigest(b"{\"exit\": 0}\n"));
    assert_eq!(
        crate::json::text(&log.member()),
        format!(
            r#"{{"path":"proof/artifacts/head-0/run-1-local/artifact.json","sha256":"{}"}}"#,
            log.sha256
        )
    );
}

#[test]
fn a_rerun_s_directory_without_one_entry_or_without_its_record_names_none() {
    let scratch = Scratch::new("log-unnamed");
    let kept = scratch.0.join("kept");
    fs::create_dir(&kept).expect("the rerun's directory is made");
    let none = named(&scratch.0, &kept).expect_err("an empty directory");
    assert_eq!(none, "the rerun's directory holds no entry");
    fs::create_dir(kept.join("one")).expect("made");
    let absent = named(&scratch.0, &kept).expect_err("an entry without a record");
    assert_eq!(absent, "No such file or directory");
    fs::write(kept.join("one/artifact.json"), b"{}").expect("written");
    named(&scratch.0, &kept).expect("one entry with its record");
    fs::create_dir(kept.join("two")).expect("made");
    let two = named(&scratch.0, &kept).expect_err("two entries");
    assert_eq!(two, "the rerun's directory holds more than one entry");
    let gone = named(&scratch.0, &scratch.0.join("absent")).expect_err("no directory");
    assert_eq!(gone, "No such file or directory");
}

/// The test uses `set_len` to exercise both sides of `LOG_BOUND` without writing a full-size fixture.
#[test]
fn a_read_takes_a_regular_file_within_the_bound_and_refuses_a_link_and_a_directory() {
    let scratch = Scratch::new("log-read");
    let record = scratch.0.join("artifact.json");
    fs::write(&record, b"{\"exit\": 1}").expect("written");
    assert_eq!(read(&record).expect("a regular file"), b"{\"exit\": 1}");
    let link = scratch.0.join("link.json");
    symlink(&record, &link).expect("the link is made");
    let linked = read(&link).expect_err("a link to the record");
    assert_eq!(linked.raw_os_error(), Some(libc::ELOOP));
    let directory = read(&scratch.0).expect_err("a directory");
    assert_eq!(directory.to_string(), "it is no regular file");
    let queue = scratch.0.join("queue.json");
    let name = std::ffi::CString::new(queue.as_os_str().as_encoded_bytes()).expect("a path");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (sent, taken) = std::sync::mpsc::channel();
    let pipe = queue.clone();
    std::thread::spawn(move || sent.send(read(&pipe).map_err(|error| error.to_string())));
    let unwritten = taken.recv_timeout(HANG).unwrap_or_else(|_| {
        // An open of a named pipe for reading and writing returns at once on Linux, with or
        // without a reader, and releases a reading thread that still waits.
        let _released = fs::OpenOptions::new().read(true).write(true).open(&queue);
        panic!("the read of a named pipe that no process has open for writing waits");
    });
    assert_eq!(unwritten, Err(String::from("it is no regular file")));
    let sized = |len: u64| {
        crate::plants::tests::sizable(len);
        fs::File::create(&record)
            .and_then(|file| file.set_len(len))
            .expect("the record takes its length");
    };
    sized(LOG_BOUND + 1);
    let long = read(&record).expect_err("a record past the bound");
    assert_eq!(
        long.to_string(),
        format!("it holds more than {LOG_BOUND} bytes")
    );
    sized(LOG_BOUND);
    assert_eq!(
        read(&record).expect("a record of the bound").len() as u64,
        LOG_BOUND
    );
}
