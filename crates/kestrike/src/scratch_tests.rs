//! A scratch directory's name has one length in every process. [`named`]
//! writes the process ID in seven decimal digits for each ID up to 2^22, the
//! largest that Linux assigns, and [`own_dir`] names its directory through it.

use crate::scratch::{named, own_dir};

#[test]
fn a_scratch_directory_s_name_has_one_length_for_every_process_id() {
    assert_eq!(named("cell", 7, 0xabc), "cell-0000007-0000000000000abc");
    let lengths = [1, 99_999, 100_000, 4_194_304].map(|pid| named("cell", pid, u64::MAX).len());
    assert_eq!(lengths, [29; 4], "a process ID up to Linux's limit of 2^22");
    let made = own_dir(&std::env::temp_dir(), "cell", 0o700);
    let name = made.file_name().unwrap().to_str().unwrap().to_owned();
    std::fs::remove_dir(&made).unwrap();
    assert_eq!(name.len(), 29, "{name}");
    let pid = format!("cell-{:07}-", std::process::id());
    assert!(name.starts_with(&pid), "{name}");
}
