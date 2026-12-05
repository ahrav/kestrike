use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::top;

#[test]
fn the_top_keeps_a_byte_that_is_no_utf8_and_loses_python_s_white_space() {
    assert_eq!(
        top(b"\x1c/x/w\xff \xe3\x80\x80\n").as_deref(),
        Some(OsStr::from_bytes(b"/x/w\xff"))
    );
    assert_eq!(top(b"../../\n").as_deref(), Some(OsStr::new("../../")));
    assert_eq!(top(b" \n"), None);
}
