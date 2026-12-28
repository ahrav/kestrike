//! [`lock`] takes the process's mapping list, selects every readable mapping of each file that the list shows
//! mapped executable, and locks those ranges in memory one by one.
//!
//! Invariants:
//!
//! - PROGRAM-FILES: [`ranges`] selects the readable mappings whose device and nonzero inode match an executable
//!   mapping of the same list.
//! - WHOLE-LIST: [`lock`] starts locking ranges only after the entire list has been read and validated.

use std::fmt;

use super::OsCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockStep {
    /// The read of the mapping list, or a line of it outside the kernel's form.
    Maps,
    /// The lock of one range.
    Lock,
}

/// `Display` writes `step=<maps|lock> errno=<code> locked=<bytes> unlocked=<bytes|unread>
/// memlock_soft=<bytes|unlimited|unread> memlock_hard=<bytes|unlimited|unread>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramUnlocked {
    pub step: LockStep,
    /// The kernel's code for the failed step, and `EINVAL` for a list outside the kernel's form.
    pub code: OsCode,
    /// Bytes of the ranges locked ahead of the failure.
    pub locked: u64,
    /// Bytes of the ranges left unlocked, the refused range among them. `None` where the list did not read
    /// whole, so the ranges are unknown.
    pub unlocked: Option<u64>,
    /// The soft and the hard limit of locked memory in bytes, read behind the failure, with `u64::MAX` for no
    /// limit. `None` where that read failed.
    pub limit: Option<(u64, u64)>,
}

impl fmt::Display for ProgramUnlocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let step = match self.step {
            LockStep::Maps => "maps",
            LockStep::Lock => "lock",
        };
        let (code, locked) = (self.code.0, self.locked);
        write!(f, "step={step} errno={code} locked={locked} unlocked=")?;
        match self.unlocked {
            Some(bytes) => write!(f, "{bytes}")?,
            None => f.write_str("unread")?,
        }
        let (soft, hard) = match self.limit {
            Some((soft, hard)) => (Some(soft), Some(hard)),
            None => (None, None),
        };
        for (name, limit) in [("memlock_soft", soft), ("memlock_hard", hard)] {
            match limit {
                Some(u64::MAX) => write!(f, " {name}=unlimited")?,
                Some(bytes) => write!(f, " {name}={bytes}")?,
                None => write!(f, " {name}=unread")?,
            }
        }
        Ok(())
    }
}

/// A file as the mapping list names it: the device's major and minor number and the inode.
type File = (u32, u32, u64);

struct Line {
    start: usize,
    end: usize,
    readable: bool,
    executable: bool,
    /// Inode zero in the mapping list yields `None`.
    file: Option<File>,
}

/// The value of `digits` in `radix`, 10 or 16, where every byte is a digit of that radix, in lowercase for 16,
/// and the value fits a `u64`. `None` for an empty field.
fn number(digits: &[u8], radix: u32) -> Option<u64> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0_u64, |value, byte| {
        let digit = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'a'..=b'f' if radix == 16 => u32::from(byte - b'a') + 10,
            _ => return None,
        };
        value
            .checked_mul(u64::from(radix))?
            .checked_add(u64::from(digit))
    })
}

/// `text` is one line of the list with its line feed stripped, in the form the kernel writes:
/// `<start>-<end> <rwx><p|s> <offset> <major>:<minor> <inode>`, then the end of the line, or one space or more
/// and the mapping's name. Every other form, and a range whose end is at or below its start, yields `None`.
fn line(text: &[u8]) -> Option<Line> {
    let mut fields = text.splitn(6, |byte| *byte == b' ');
    let mut range = fields.next()?.splitn(2, |byte| *byte == b'-');
    let start = usize::try_from(number(range.next()?, 16)?).ok()?;
    let end = usize::try_from(number(range.next()?, 16)?).ok()?;
    let &[read, write, execute, share] = fields.next()? else {
        return None;
    };
    let flag = |byte: u8, set: u8| match byte {
        b'-' => Some(false),
        byte if byte == set => Some(true),
        _ => None,
    };
    let (readable, _) = (flag(read, b'r')?, flag(write, b'w')?);
    let executable = flag(execute, b'x')?;
    if !matches!(share, b'p' | b's') {
        return None;
    }
    number(fields.next()?, 16)?;
    let mut device = fields.next()?.splitn(2, |byte| *byte == b':');
    let major = u32::try_from(number(device.next()?, 16)?).ok()?;
    let minor = u32::try_from(number(device.next()?, 16)?).ok()?;
    let inode = number(fields.next()?, 10)?;
    if start >= end {
        return None;
    }
    Some(Line {
        start,
        end,
        readable,
        executable,
        file: (inode != 0).then_some((major, minor, inode)),
    })
}

/// `list` contains the process's mapping list. A list that lacks its final line feed, or holds a line that
/// [`line`] refuses, yields `None`.
pub(super) fn ranges(list: &[u8]) -> Option<Vec<(usize, usize)>> {
    let lines = list
        .strip_suffix(b"\n")?
        .split(|byte| *byte == b'\n')
        .map(line)
        .collect::<Option<Vec<Line>>>()?;
    let program: Vec<File> = lines
        .iter()
        .filter(|line| line.executable)
        .filter_map(|line| line.file)
        .collect();
    let own = |line: &&Line| line.readable && line.file.is_some_and(|file| program.contains(&file));
    let ranges = lines.iter().filter(own);
    Some(ranges.map(|line| (line.start, line.end)).collect())
}

/// `list` contains the process's mapping list or a read error code. `lock` takes a range's start and its
/// length in bytes. On success, the function returns the number of bytes locked.
///
/// # Errors
///
/// A read error or a `None` result from [`ranges`] ends processing at `Maps`, before locking begins. The first
/// error from `lock` ends processing at `Lock`.
pub(super) fn lock(
    list: Result<Vec<u8>, OsCode>,
    mut lock: impl FnMut(usize, usize) -> Result<(), OsCode>,
    limit: impl FnOnce() -> Option<(u64, u64)>,
) -> Result<u64, ProgramUnlocked> {
    let locked = (|| {
        let list = list.map_err(|code| (LockStep::Maps, code, 0, None))?;
        let malformed = (LockStep::Maps, OsCode(libc::EINVAL), 0, None);
        let ranges = ranges(&list).ok_or(malformed)?;
        let bytes = |&(start, end): &(usize, usize)| (end - start) as u64;
        let total = ranges.iter().map(bytes).fold(0_u64, u64::saturating_add);
        let mut locked = 0_u64;
        for range in &ranges {
            let unlocked = Some(total.saturating_sub(locked));
            lock(range.0, range.1 - range.0)
                .map_err(|code| (LockStep::Lock, code, locked, unlocked))?;
            locked = locked.saturating_add(bytes(range));
        }
        Ok(locked)
    })();
    locked.map_err(|(step, code, locked, unlocked)| ProgramUnlocked {
        step,
        code,
        locked,
        unlocked,
        limit: limit(),
    })
}
