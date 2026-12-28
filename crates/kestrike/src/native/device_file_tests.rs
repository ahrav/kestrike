//! The placement of a device file's accesses inside the function's first memory region, over an ordinary file that stands in for the device file, and the rule that reads a request's answer.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::PathBuf;

use super::{Region, answered, whole};

/// A scratch file of `bytes` and a region of `size` bytes from `at` over it.
fn region(bytes: &[u8], at: u64, size: u64) -> (Region, PathBuf) {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "device-file", 0o700);
    let path = dir.join("device");
    fs::write(&path, bytes).unwrap();
    let file = File::options().read(true).write(true).open(&path).unwrap();
    (Region { file, at, size }, dir)
}

/// A write of four bytes lands little-endian at the region's place plus the offset, reads back from there, and leaves every other byte of the file as it stood.
#[test]
fn an_access_lands_little_endian_at_the_region_s_place() {
    let (region, dir) = region(&[0xaa; 64], 16, 32);
    region.write_u32(0x14, 0x0046_4000).unwrap();
    let read = region.read_u32(0x14);
    let bytes = fs::read(dir.join("device")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(read.unwrap(), 0x0046_4000);
    let mut expected = [0xaa; 64];
    expected[36..40].copy_from_slice(&[0x00, 0x40, 0x46, 0x00]);
    assert_eq!(bytes, expected);
}

/// An access whose four bytes would end past the region is refused with `InvalidInput`, and a refused write leaves the file as it stood: the bytes behind the region are another region's.
#[test]
fn an_access_that_would_end_past_the_region_is_refused_and_writes_nothing() {
    let (region, dir) = region(&[0xaa; 64], 16, 32);
    let kinds: Vec<_> = [29, 32, u64::MAX]
        .into_iter()
        .flat_map(|offset| {
            let read = region.read_u32(offset).map(drop);
            [read, region.write_u32(offset, 0)].map(|access| access.map_err(|error| error.kind()))
        })
        .collect();
    let last = region.read_u32(28);
    let bytes = fs::read(dir.join("device")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(kinds, [Err(ErrorKind::InvalidInput); 6]);
    assert_eq!(last.unwrap(), 0xaaaa_aaaa, "the region's last four bytes");
    assert_eq!(bytes, [0xaa; 64]);
}

/// A request failed where it answered a negative number and no other: the group's request for a device file answers the new descriptor's number, so a rule that took every nonzero answer for a failure would leave that descriptor with no owner, and one that let a negative answer through would hand it on as a descriptor.
#[test]
fn a_request_failed_where_it_answered_a_negative_number_and_no_other() {
    let answers = [-1, i32::MIN, 0, 7, i32::MAX].map(|answer| answered(answer).is_ok());
    assert_eq!(answers, [false, false, true, true, true]);
}

/// An access of a register is made again behind an interruption, which moved no byte, and behind nothing else. A count other than four is refused with no second access, so a rule that went on behind a short count, as a stream's helpers do, would write a register in two parts beneath one call; an error ends the access where it is made. Each row scripts the answers of the accesses in turn, with four for any access past the script, and holds the result and the count of accesses made.
#[test]
fn an_access_is_made_again_behind_an_interruption_and_behind_nothing_else() {
    let made = |answers: &[Result<usize, ErrorKind>]| {
        let mut made = 0;
        let result = whole(|| {
            let answer = answers.get(made).copied().unwrap_or(Ok(4));
            made += 1;
            answer.map_err(Into::into)
        });
        (result.map_err(|error| error.kind()), made)
    };
    let interrupted = Err(ErrorKind::Interrupted);
    assert_eq!(made(&[Ok(4)]), (Ok(()), 1));
    assert_eq!(made(&[interrupted, interrupted, Ok(4)]), (Ok(()), 3));
    assert_eq!(made(&[Ok(2), Ok(2)]), (Err(ErrorKind::UnexpectedEof), 1));
    assert_eq!(made(&[Ok(0)]), (Err(ErrorKind::UnexpectedEof), 1));
    assert_eq!(
        made(&[Err(ErrorKind::BrokenPipe)]),
        (Err(ErrorKind::BrokenPipe), 1)
    );
}
