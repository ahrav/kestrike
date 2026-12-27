//! `identity` uses the kernel's 37-byte UUID record as its input size limit.

use super::super::hosted::identity;
use super::*;

/// The kernel emits 32 hexadecimal digits, four hyphens and one line feed per UUID.
const KERNEL_BYTES: usize = 32 + 4 + 1;

/// `identity` applies the 37-byte limit to the raw input. A second line feed pushes the input to 38 bytes even though both inputs trim to the same UUID.
#[test]
fn a_start_s_identity_is_read_under_the_bound_of_one_read_of_the_kernel_s_source() {
    let dir = scratch("identity");
    let source = dir.join("uuid");
    let read_of = |text: String| {
        std::fs::write(&source, text).unwrap();
        identity(&source)
    };
    let whole = read_of(format!("{RUN}\n"));
    let longer = read_of(format!("{RUN}\n\n"));
    let kernel = identity(Path::new("/proc/sys/kernel/random/uuid"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(RUN.len() + 1, KERNEL_BYTES, "the premise: the fixture");
    assert_eq!(whole.as_deref().map(str::trim), Ok(RUN), "37 bytes");
    let refused = "the start's identity: its source holds more than 37 bytes";
    assert_eq!(longer, Err(refused.to_owned()), "38 bytes");
    let kernel = kernel.expect("the kernel's own source gives an identity");
    assert_eq!(
        kernel.len(),
        KERNEL_BYTES,
        "the kernel's source: {kernel:?}"
    );
}

/// A blocking read-only open of a FIFO waits for a writer. The test waits five seconds for `identity` to
/// return. After a timeout, the test attempts nonblocking writer opens while the reader thread is running so
/// a blocked FIFO open can finish before the test reports failure.
#[test]
fn a_fifo_with_no_writer_in_the_identity_s_place_is_refused_without_a_wait() {
    let dir = scratch("identity-fifo");
    let source = dir.join("uuid");
    crate::bind::fixture::make_fifo(&source);
    let (done, outcome) = mpsc::channel();
    let read = source.clone();
    let reader = std::thread::spawn(move || done.send(identity(&read)).unwrap());
    let answer = outcome.recv_timeout(Duration::from_secs(5));
    while answer.is_err() && !reader.is_finished() {
        let mut writer = File::options();
        drop(
            writer
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&source),
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    reader.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let refused = answer.expect("the call returned within five seconds");
    let said = refused.expect_err("a FIFO gives no identity");
    assert!(said.starts_with("the start's identity: "), "{said}");
}
