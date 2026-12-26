//! `rename-noreplace FROM TO` renames `FROM` to `TO` by one `renameat2` system call with the flag
//! `RENAME_NOREPLACE`, its only call that changes a directory. It invokes the system call by its
//! number through the C library's `syscall`. It exits 0 where that call renamed,
//! 1 when `renameat2` reports `EEXIST`, and 2 for a usage error and every other error, a kernel or
//! file system that refuses the flag included. On exit 1 or 2, the command attempts to write one
//! diagnostic to standard error.

pub const NAME: &str = "rename-noreplace";

#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::ffi::CString;
    use std::io;
    use std::os::fd::AsFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use crate::stream::emit;

    let said = |line: String, code: u8| {
        let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {line}\n"));
        code
    };
    let [from, to] = args else {
        return said("usage: rename-noreplace FROM TO".to_owned(), 2);
    };
    let shown = format!(
        "{} to {}",
        Path::new(from).display(),
        Path::new(to).display()
    );
    let (Ok(source), Ok(target)) = (CString::new(from.as_bytes()), CString::new(to.as_bytes()))
    else {
        return said(format!("{shown}: a path holds a NUL byte"), 2);
    };
    type Word = libc::c_long;
    let (cwd, flags, unused): (Word, Word, Word) = (
        Word::from(libc::AT_FDCWD),
        libc::RENAME_NOREPLACE as Word,
        0,
    );
    // SAFETY: `source` and `target` are NUL-terminated strings that live until the call returns,
    // and `AT_FDCWD` resolves each relative path from the working directory. musl's `syscall`
    // reads six words behind the number, and the kernel's `renameat2` reads the first five.
    let status = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            cwd,
            source.as_ptr() as Word,
            cwd,
            target.as_ptr() as Word,
            flags,
            unused,
        )
    };
    if status == 0 {
        return 0;
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::EEXIST) => said(
            format!(
                "{shown}: an entry stands at {}: {error}",
                Path::new(to).display()
            ),
            1,
        ),
        _ => said(format!("{shown}: {error}"), 2),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"rename-noreplace: error: the rename needs Linux\n");
    2
}
