use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub struct Watch(OwnedFd);

impl Watch {
    pub fn of(directory: &Path) -> Self {
        let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).expect("a path");
        // SAFETY: a return of 0 or more from `inotify_init1` is a new descriptor that `Watch` owns.
        // `inotify_add_watch` reads the NUL-terminated `path`, which outlives the call.
        unsafe {
            let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
            assert!(fd >= 0, "{}", std::io::Error::last_os_error());
            let watch = Self(OwnedFd::from_raw_fd(fd));
            let added = libc::inotify_add_watch(
                watch.0.as_raw_fd(),
                path.as_ptr(),
                libc::IN_CREATE | libc::IN_MOVED_TO,
            );
            assert!(added >= 0, "{}", std::io::Error::last_os_error());
            watch
        }
    }

    pub fn made(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            // SAFETY: `read` writes at most `buffer.len()` bytes into `buffer`.
            let count =
                unsafe { libc::read(self.0.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
            let Ok(count) = usize::try_from(count) else {
                let error = std::io::Error::last_os_error();
                assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock, "{error}");
                return names;
            };
            // An inotify event is four 32-bit words followed by a NUL-padded name. The fourth word
            // holds the padded name's length.
            let mut at = 0;
            while at < count {
                let length = u32::from_ne_bytes(
                    buffer[at + 12..at + 16]
                        .try_into()
                        .expect("the length word"),
                ) as usize;
                let name = &buffer[at + 16..at + 16 + length];
                let end = name.iter().position(|&byte| byte == 0).unwrap_or(length);
                names.push(String::from_utf8_lossy(&name[..end]).into_owned());
                at += 16 + length;
            }
            if count == 0 {
                return names;
            }
        }
    }
}
