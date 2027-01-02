//! Forked-child cases choose their hard limit with [`Limit::ceiling`] and read a started program's
//! limits with [`Limit::shown`]. Each limit is a byte count in a `u64`; `None` stands for
//! `unlimited`. [`free_descriptors`] starts a child with a count of free descriptor numbers.
#![cfg(target_os = "linux")]

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// A resource limit whose row of `/proc/<pid>/limits` counts bytes.
#[derive(Clone, Copy)]
pub(crate) enum Limit {
    /// `RLIMIT_FSIZE`, which a shell's `ulimit -f` counts in blocks of 512 or 1,024 bytes.
    FileSize,
    /// `RLIMIT_AS`, which a shell's `ulimit -v` counts in kibibytes.
    AddressSpace,
}

impl Limit {
    /// `ceiling` gives the hard limit a case sets in a forked child: the smaller of `top` and the
    /// test process's own hard limit, which is the highest hard limit an unprivileged child can
    /// set. `ceiling` gives one byte less where that count is a multiple of 512 bytes for
    /// `FileSize` or of 1,024 bytes for `AddressSpace`: a limit step that counts in a shell's
    /// blocks or kibibytes then stops short of the ceiling, and the case reads the difference.
    ///
    /// # Panics
    ///
    /// `ceiling` panics where `getrlimit64` fails and where the smaller of the two limits is 0.
    pub(crate) fn ceiling(self, top: u64) -> u64 {
        let mut own = libc::rlimit64 {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit64` writes the process's limits into the local `own`.
        let (read, unit) = unsafe {
            match self {
                Limit::FileSize => (libc::getrlimit64(libc::RLIMIT_FSIZE, &mut own), 512),
                Limit::AddressSpace => (libc::getrlimit64(libc::RLIMIT_AS, &mut own), 1024),
            }
        };
        assert_eq!(read, 0, "getrlimit64: {}", std::io::Error::last_os_error());
        let capped = own.rlim_max.min(top);
        let odd = if capped.is_multiple_of(unit) {
            capped.checked_sub(1)
        } else {
            Some(capped)
        };
        odd.expect("the test process holds a hard limit above 0")
    }

    /// `shown` gives the soft and the hard limit of this resource from `limits`, the bytes of a
    /// `/proc/<pid>/limits`. It takes bytes that are UTF-8 and end in a line feed, in which the
    /// resource's row stands once with three columns: the soft limit, the hard limit and the unit
    /// `bytes`. A limit is `unlimited` or decimal digits within a `u64`.
    ///
    /// # Errors
    ///
    /// `shown` returns an error for bytes that fail UTF-8 decoding, for a text in which the row
    /// is absent or repeated or that lacks a final line feed, for a row with other columns, and
    /// for a limit column of another form.
    pub(crate) fn shown(self, limits: &[u8]) -> Result<[Option<u64>; 2], String> {
        let name = match self {
            Limit::FileSize => "Max file size",
            Limit::AddressSpace => "Max address space",
        };
        let text = std::str::from_utf8(limits).map_err(|fault| format!("the limits: {fault}"))?;
        let mut rows = text.lines().filter_map(|line| line.strip_prefix(name));
        let (true, Some(row), None) = (text.ends_with('\n'), rows.next(), rows.next()) else {
            return Err(format!("{name:?} is no one whole row of {text:?}"));
        };
        let columns: Vec<&str> = row.split_whitespace().collect();
        let [soft, hard, "bytes"] = columns.as_slice() else {
            return Err(format!("{name}: {row:?} holds no two limits in bytes"));
        };
        let limit = |column: &str| match column {
            "unlimited" => Ok(None),
            digits if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                let count = digits.parse().map(Some);
                count.map_err(|fault| format!("{name}: {digits:?}: {fault}"))
            }
            other => Err(format!("{name}: {other:?} is no limit")),
        };
        Ok([limit(soft)?, limit(hard)?])
    }
}

/// The child starts with `free` descriptor numbers free below its soft limit on open descriptors,
/// which the hook sets to 3 and `free`: it asks `FD_CLOEXEC` for each number from 3 up to that
/// limit, so a descriptor the child inherits there is closed at `exec`, and the child holds its
/// three streams and may open `free` descriptors more. A limit alone is a ceiling and no count of
/// free numbers: a descriptor that the child inherits below it takes one of them.
pub(crate) fn free_descriptors(command: &mut Command, free: libc::c_int) {
    let soft = libc::rlim_t::try_from(3 + free).expect("a count of descriptors");
    // SAFETY: the hook runs in the forked child ahead of `exec`. It calls `getrlimit`, `fcntl` with
    // integer arguments and `setrlimit`, each a single system call that takes no lock and allocates
    // nothing, on a local `rlimit` and on the two numbers it captured, and `last_os_error` where a
    // limit's call fails.
    unsafe {
        command.pre_exec(move || {
            let mut limit: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            for descriptor in 3..3 + free {
                libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            limit.rlim_cur = soft;
            if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[test]
fn a_limits_text_gives_its_row_s_two_limits_or_a_named_refusal() {
    let read = |text: &str| Limit::FileSize.shown(text.as_bytes());
    assert_eq!(
        read("Max cpu time 1 2 seconds\nMax file size  7  unlimited  bytes \n"),
        Ok([Some(7), None])
    );
    let twice = "Max file size 1 2 bytes\nMax file size 1 2 bytes\n";
    for refused in [
        "Max file locks 1 2 locks\n",
        "Max file size 1 2 bytes",
        twice,
        "Max file size 1 bytes\n",
        "Max file size 1 2 3 bytes\n",
        "Max file size 1 2 files\n",
        "Max file size +1 2 bytes\n",
        "Max file size 1 18446744073709551616 bytes\n",
    ] {
        assert!(read(refused).is_err(), "{refused:?}");
    }
    let host = std::fs::read("/proc/self/limits").expect("the process limits read");
    for limit in [Limit::FileSize, Limit::AddressSpace] {
        assert!(limit.shown(&host).is_ok(), "{:?}", limit.shown(&host));
    }
}
