//! What the tool says of a failed build's saved output where the file system returns its error at
//! the file's close, as a network file system can for a full quota.

use std::fs;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Output};

use super::{close, kept};
use crate::paths::tests::Scratch;

/// A close that ends with an error is reported as an output that is not known to be whole, though
/// each write before it succeeded; a close that succeeds names the file's place.
#[test]
fn a_saved_output_whose_close_fails_is_not_reported_as_kept() {
    let scratch = Scratch::new("build-record-close");
    let built = Output {
        status: ExitStatus::from_raw(101 << 8),
        stdout: b"messages\n".to_vec(),
        stderr: b"an error\n".to_vec(),
    };
    let (whole, cut) = (scratch.0.join("whole"), scratch.0.join("cut"));
    assert_eq!(
        kept(&whole, &built, close),
        format!("in {}", whole.display())
    );
    let failing = |file| {
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::EDQUOT))
    };
    let error = io::Error::from_raw_os_error(libc::EDQUOT);
    assert_eq!(
        kept(&cut, &built, failing),
        format!(
            "not known to be kept whole: the close of {} ended with {error}",
            cut.display()
        )
    );
    for path in [&whole, &cut] {
        let text = fs::read_to_string(path).expect("the file reads");
        assert_eq!(text, "an error\nmessages\n");
    }
}
