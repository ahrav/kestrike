//! The form of `cell_form.rs` over the cell of the io2 kind's start commit, laid over that file where the module is built in that commit's tree, beside the `io2` that the root's doc names. No `mod` line names it, and a case of `forms_tests` holds it to the names and the signatures of the compiled form.

use std::path::Path;

use super::super::cell::inputs::Reader;
use super::super::cell::measure::fits;

/// A refusal of the variable `short` by its name, the value it holds and the rule it breaks. This cell has no writer of a shown value, so `value` stands whole, with its control characters as they are, where this tree's form escapes them and cuts a value above 200 bytes.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    format!("{}: {value}: {rule}", Reader::name(short))
}

/// The refusal of a state directory whose resolution gave `unread`.
pub(super) fn misplaced(state: &Path, unread: std::io::ErrorKind) -> String {
    let rule = format!("a path that resolves: the read gave {unread:?}");
    refused("STATE", &state.display().to_string(), &rule)
}

/// Holds the span of `bytes` to a volume of `size` bytes with one block of 4,096 bytes behind it.
pub(super) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    let rule = format!("at least 4096 bytes below the device's size, {size} bytes");
    match fits(bytes, size) {
        true => Ok(()),
        false => Err(refused("BYTES", &bytes.to_string(), &rule)),
    }
}

/// The serial at the sysfs attribute `path` below the root `sys`, less one final line feed and the spaces that then end it. This cell shows its siblings no read of an attribute that keeps its leading white space, so the read is stated here: one open with no link followed at the name, of a regular file of at most 4,096 bytes in UTF-8 on the mount of `sys`, which is of sysfs where `sys` is its root. `None` where a check or a read fails.
pub(super) fn serial_shown(sys: &Path, path: &Path) -> Option<String> {
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    /// `mount` returns the mount ID of `file` and whether `file` is the root of that mount.
    fn mount(file: &File) -> Option<(u64, bool)> {
        let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
        let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
        let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
        // SAFETY: the path is an empty string that ends in NUL, and `found` is writable for one `statx` record.
        let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
        if result != 0 {
            return None;
        }
        // SAFETY: the record was zeroed, and all-zero bytes are a valid `statx` record.
        let found = unsafe { found.assume_init() };
        let root = libc::STATX_ATTR_MOUNT_ROOT as u64;
        let known = found.stx_mask & mask != 0 && found.stx_attributes_mask & root != 0;
        known.then_some((found.stx_mnt_id, found.stx_attributes & root != 0))
    }
    fn on_sysfs(file: &File) -> bool {
        let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
        // SAFETY: `found` is writable for one `statfs` record.
        if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
            return false;
        }
        // SAFETY: the record was zeroed, and all-zero bytes are a valid `statfs` record.
        let found = unsafe { found.assume_init() };
        found.f_type == libc::SYSFS_MAGIC
    }
    const LIMIT: u64 = 4096;
    let root = File::open(sys).ok()?;
    let (base, mounted) = mount(&root)?;
    if mounted && !on_sysfs(&root) {
        return None;
    }
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut options = std::fs::OpenOptions::new();
    let file = options.read(true).custom_flags(flags).open(path).ok()?;
    if !file.metadata().ok()?.is_file() || mount(&file)?.0 != base {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let mut field = String::from_utf8(bytes).ok()?;
    if field.ends_with('\n') {
        field.pop();
    }
    field.truncate(field.trim_end_matches(' ').len());
    Some(field)
}
