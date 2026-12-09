#![cfg(target_os = "linux")]

use std::fs::File;
use std::os::fd::{AsFd as _, AsRawFd as _, FromRawFd as _, OwnedFd};

use super::columns_on;

/// `terminal_of` opens a pseudoterminal and sets its window to `columns` columns; it gives the
/// controlling end and the terminal's end.
fn terminal_of(columns: u16) -> (OwnedFd, OwnedFd) {
    let (mut controller, mut terminal) = (-1, -1);
    let size = libc::winsize {
        ws_row: 24,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `openpty` writes one descriptor through each of the first two pointers, which name
    // live integers; the name and the settings are null, and `size` is live for the call.
    let opened = unsafe {
        libc::openpty(
            &raw mut controller,
            &raw mut terminal,
            std::ptr::null_mut(),
            std::ptr::null(),
            &raw const size,
        )
    };
    assert_eq!(opened, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `openpty` returned 0, so both descriptors are open and this call alone owns them.
    unsafe {
        (
            OwnedFd::from_raw_fd(controller),
            OwnedFd::from_raw_fd(terminal),
        )
    }
}

#[test]
fn the_columns_are_the_window_s_on_a_terminal_and_none_on_another_descriptor() {
    for columns in [40, 0, 120] {
        let (_controller, terminal) = terminal_of(columns);
        assert_eq!(columns_on(terminal.as_fd()), Some(columns));
    }
    let file = File::open("/dev/null").expect("the null device opens");
    assert_eq!(columns_on(file.as_fd()), None);
    let (read, _write) = std::io::pipe().expect("a pipe");
    assert!(read.as_raw_fd() >= 0);
    assert_eq!(columns_on(read.as_fd()), None);
}
