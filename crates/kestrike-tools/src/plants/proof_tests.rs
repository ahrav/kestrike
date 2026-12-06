//! The copy of a head's helper: the bound its read keeps, and the two refusals by size.

use std::fs;
use std::io;

use super::{HELPER_BOUND, copy_within};
use crate::paths::tests::Scratch;

/// A source one byte longer than the file size limit that stood at the read is refused with `EFBIG`
/// by the bound that read kept, and no copy is staged: the test process's own limit stays infinite,
/// as a limit raised between the read and the write's check would read. A source as long as that
/// limit is staged and returned whole.
#[test]
fn a_copy_that_filled_the_limit_s_bound_is_refused_by_that_bound() {
    let scratch = Scratch::new("copy-bound");
    let (from, to) = (scratch.0.join("from"), scratch.0.join("to"));
    fs::write(&from, b"0123456789").expect("written");
    let refused =
        copy_within(&from, &to, 6).expect_err("the read filled a bound of 5 bytes and one");
    assert_eq!(refused.raw_os_error(), Some(libc::EFBIG));
    assert!(!to.exists(), "no prefix is staged");
    let whole = copy_within(&from, &to, 11).expect("a source as long as the limit is copied");
    assert_eq!(whole, b"0123456789");
    assert_eq!(fs::read(&to).expect("the copy reads"), b"0123456789");
}

/// A source one byte past 16 MiB is refused by that bound with its own text, under an infinite limit
/// and under a limit of exactly 16 MiB, where the read also fills the limit's bound; a source of
/// exactly 16 MiB is copied. Each source is sparse.
#[test]
fn a_copy_past_16_mib_is_refused_with_its_own_text_before_the_limit_s() {
    let scratch = Scratch::new("copy-large");
    let (from, to) = (scratch.0.join("from"), scratch.0.join("to"));
    let sized = |len: u64| {
        crate::plants::tests::sizable(len);
        fs::File::create(&from)
            .and_then(|file| file.set_len(len))
            .expect("the source takes its length");
    };
    sized(HELPER_BOUND + 1);
    for bound in [u64::MAX, HELPER_BOUND + 1] {
        let refused = copy_within(&from, &to, bound).expect_err("a source past 16 MiB");
        assert_eq!(refused.kind(), io::ErrorKind::Other, "{bound}");
        assert_eq!(
            refused.to_string(),
            format!("`{}` holds more than {HELPER_BOUND} bytes", from.display()),
            "{bound}"
        );
        assert!(!to.exists(), "{bound}: no copy is staged");
    }
    sized(HELPER_BOUND);
    let whole = copy_within(&from, &to, u64::MAX).expect("a source of 16 MiB is copied");
    assert_eq!(whole.len() as u64, HELPER_BOUND);
}
