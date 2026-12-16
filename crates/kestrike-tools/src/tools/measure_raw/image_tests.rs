use std::fs::{self, Permissions};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::PathBuf;

use super::*;
use crate::measure::sha256;
use crate::paths::tests::Scratch;

const BYTES: &[u8] = b"\x7fELF the bytes of a tools binary";

fn file(scratch: &Scratch, name: &str, bytes: &[u8], mode: u32) -> PathBuf {
    let path = scratch.0.join(name);
    fs::write(&path, bytes).expect("the file is written");
    fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
    path
}

#[test]
fn the_image_holds_the_admitted_bytes_under_their_digest_whatever_the_file_then_holds() {
    let scratch = Scratch::new("measure-raw-image-copy");
    let path = file(&scratch, "tools", BYTES, 0o700);
    let image = Image::of(&path).expect("the file is imaged");
    assert_eq!(image.sha256(), sha256::hex(BYTES));
    fs::write(&path, b"other bytes, of another length than the first").expect("rewritten");
    assert_eq!(fs::read(image.path()).expect("the image reads"), BYTES);
    assert_eq!(image.sha256(), sha256::hex(BYTES));
}

#[test]
fn the_image_refuses_a_write_a_growth_and_a_shrinking() {
    let scratch = Scratch::new("measure-raw-image-seals");
    let path = file(&scratch, "tools", BYTES, 0o700);
    let image = Image::of(&path).expect("the file is imaged");
    let written = image
        .sealed
        .write_at(b"x", 0)
        .expect_err("a write is refused");
    assert_eq!(written.raw_os_error(), Some(libc::EPERM));
    for length in [0, BYTES.len() as u64 + 1] {
        let resized = image
            .sealed
            .set_len(length)
            .expect_err("a new length is refused");
        assert_eq!(resized.raw_os_error(), Some(libc::EPERM), "{length}");
    }
    // SAFETY: `image.sealed` keeps its descriptor valid throughout `fcntl`.
    let seals = unsafe { libc::fcntl(image.sealed.as_raw_fd(), libc::F_GET_SEALS) };
    assert_eq!(seals & SEALS, SEALS);
    assert_eq!(fs::read(image.path()).expect("the image reads"), BYTES);
}

#[test]
fn a_tools_path_that_is_no_executable_regular_file_is_refused() {
    let scratch = Scratch::new("measure-raw-image-refused");
    let refused = |path: &Path| Image::of(path).err().expect("the path is refused");
    let plain = file(&scratch, "plain", BYTES, 0o600);
    let reason = refused(&plain);
    assert!(reason.ends_with("is no executable file"), "{reason}");
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } != 0 {
        let others = file(&scratch, "others", BYTES, 0o411);
        let reason = refused(&others);
        let denied = io::Error::from_raw_os_error(libc::EACCES);
        assert!(
            reason.ends_with(&format!(
                "is no file the command's user may execute: {denied}"
            )),
            "{reason}"
        );
    }
    let directory = scratch.0.join("directory");
    fs::create_dir(&directory).expect("the directory is made");
    let reason = refused(&directory);
    assert!(
        reason.ends_with("is no regular file of at most 1073741824 bytes"),
        "{reason}"
    );
    let wide = file(&scratch, "wide", BYTES, 0o700);
    let sparse = fs::File::options().write(true).open(&wide);
    let sparse = sparse.expect("the file opens");
    sparse
        .set_len(IMAGE_MAX_BYTES + 1)
        .expect("the file is sized");
    let reason = refused(&wide);
    assert!(
        reason.ends_with("is no regular file of at most 1073741824 bytes"),
        "{reason}"
    );
    sparse.set_len(0).expect("the file is emptied");
    let reason = refused(&scratch.0.join("absent"));
    assert!(reason.contains("No such file or directory"), "{reason}");
    let reason = refused(Path::new("/dev/null"));
    assert!(reason.contains("is no regular file"), "{reason}");
    let script = file(&scratch, "script", b"#!/bin/sh\nexit 0\n", 0o700);
    let reason = refused(&script);
    assert!(
        reason.ends_with("the file does not start as an ELF program"),
        "{reason}"
    );
}

#[test]
fn a_taken_copy_holds_its_bytes_sealed_and_a_child_reads_them_under_the_same_name() {
    let bytes = b"the bytes of a run's samples\n";
    let taken = Taken::of(bytes.to_vec()).expect("the copy is made");
    assert_eq!(taken.bytes(), bytes);
    assert_eq!(fs::read(taken.path()).expect("the copy reads"), bytes);
    let written = taken
        .sealed
        .write_at(b"x", 0)
        .expect_err("a write is refused");
    assert_eq!(written.raw_os_error(), Some(libc::EPERM));
    let resized = taken
        .sealed
        .set_len(0)
        .expect_err("a new length is refused");
    assert_eq!(resized.raw_os_error(), Some(libc::EPERM));
    let child = std::process::Command::new("cat")
        .arg(taken.path())
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the child runs");
    assert!(child.status.success(), "{child:?}");
    assert_eq!(
        child.stdout, bytes,
        "the child inherits the descriptor and reads the copy under the parent's name for it"
    );
    let empty = Taken::of(Vec::new()).expect("the copy of no byte is made");
    assert_eq!(fs::read(empty.path()).expect("the copy reads"), b"");
}

/// `Changed` yields `rest` and makes `change` on `writer` once, at the read that returns the
/// end of `rest`: behind the last byte a copy takes from it and ahead of the copy's next step.
struct Changed<'c> {
    rest: &'c [u8],
    writer: &'c File,
    change: Option<Change<'c>>,
}

impl Read for Changed<'_> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        let count = self.rest.read(block)?;
        if count == 0
            && let Some(change) = self.change.take()
        {
            change(self.writer)?;
        }
        Ok(count)
    }
}

#[test]
fn a_tools_image_that_a_writer_changed_ahead_of_its_seals_is_refused_behind_them() {
    let length = BYTES.len() as u64;
    let read = sha256::hex(BYTES);
    let changed = |change: Change<'_>| {
        let image = memory_file().expect("a memory file is made");
        let name = format!("/proc/self/fd/{}", image.as_raw_fd());
        let writer = File::options().write(true).open(name);
        let writer = writer.expect("a writer of the command's user opens the image");
        let source = Changed {
            rest: BYTES,
            writer: &writer,
            change: Some(change),
        };
        let copied = Image::copied(source, length, image);
        let late = writer
            .write_at(b"x", 0)
            .expect_err("a write behind the seals");
        assert_eq!(late.raw_os_error(), Some(libc::EPERM));
        copied
            .map(|image| image.sha256().to_owned())
            .map_err(|error| error.to_string())
    };
    let other = Err("the sealed copy holds other bytes than the command read".to_owned());
    assert_eq!(
        changed(&|writer| writer.write_all_at(b"THE", 8)),
        other,
        "other bytes of the same length behind the ELF mark"
    );
    assert_eq!(
        changed(&|writer| writer.write_all_at(b"\r", length - 1)),
        other,
        "another last byte"
    );
    let resized = Err("the sealed copy holds another length".to_owned());
    assert_eq!(
        changed(&|writer| writer.write_all_at(b"x", length)),
        resized
    );
    assert_eq!(changed(&|writer| writer.set_len(length - 1)), resized);
    assert_eq!(changed(&|_| Ok(())), Ok(read.clone()), "an unchanged image");
}

type Change<'c> = &'c dyn Fn(&File) -> io::Result<()>;

#[test]
fn a_copy_that_a_writer_changed_ahead_of_its_seals_is_refused_behind_them() {
    let bytes = b"the bytes of a run's samples\n";
    let length = bytes.len() as u64;
    let changed = |change: Change<'_>| {
        let mut copy = inherited_file().expect("a memory file is made");
        copy.write_all(bytes).expect("the copy is written");
        let name = format!("/proc/self/fd/{}", copy.as_raw_fd());
        let writer = File::options().write(true).open(name);
        let writer = writer.expect("a writer of the command's user opens the copy");
        change(&writer).expect("the writer changes the copy ahead of its seals");
        let kept = Taken::kept(copy, bytes.to_vec());
        let late = writer
            .write_at(b"x", 0)
            .expect_err("a write behind the seals");
        assert_eq!(late.raw_os_error(), Some(libc::EPERM));
        kept
    };
    let other = "the sealed copy holds other bytes than the command read";
    let changes: [(&str, Change<'_>); 4] = [
        ("other bytes of the same length", &|writer| {
            writer.write_all_at(b"THE", 0)
        }),
        ("another last byte", &|writer| {
            writer.write_all_at(b"\r", length - 1)
        }),
        ("one byte more", &|writer| writer.write_all_at(b"x", length)),
        ("one byte fewer", &|writer| writer.set_len(length - 1)),
    ];
    for (what, change) in changes {
        let refused = changed(change).map(|taken| taken.path());
        let refused = refused.expect_err(what);
        assert_eq!(refused.to_string(), other, "{what}");
    }
    let same = changed(&|_| Ok(())).expect("an unchanged copy is kept");
    assert_eq!(same.bytes(), bytes);
    assert_eq!(fs::read(same.path()).expect("the copy reads"), bytes);
}
