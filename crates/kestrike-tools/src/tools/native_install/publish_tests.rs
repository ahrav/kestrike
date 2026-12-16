use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{NEW_FILE_PREFIX, created, replaced};
use crate::paths::tests::Scratch;

/// `Cut` returns an error on every read after it exhausts `given`.
struct Cut<'a> {
    given: &'a [u8],
}

impl Read for Cut<'_> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        if self.given.is_empty() {
            return Err(io::Error::other("cut"));
        }
        let taken = self.given.len().min(block.len());
        block[..taken].copy_from_slice(&self.given[..taken]);
        self.given = &self.given[taken..];
        Ok(taken)
    }
}

fn unread() -> io::Result<u32> {
    Err(io::Error::other("unread"))
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

fn mode(file: &Path) -> u32 {
    fs::metadata(file).unwrap().permissions().mode() & 0o7777
}

struct Places {
    _scratch: Scratch,
    file: PathBuf,
    beside: PathBuf,
}

fn places(case: &str) -> Places {
    let scratch = Scratch::new(case);
    let (kept, beside) = (scratch.0.join("kept"), scratch.0.join("beside"));
    fs::create_dir(&kept).unwrap();
    fs::create_dir(&beside).unwrap();
    Places {
        file: kept.join("file"),
        beside,
        _scratch: scratch,
    }
}

#[test]
fn an_absent_file_takes_the_whole_input_at_mode_0666_less_the_mask() {
    let Places {
        file,
        beside,
        _scratch,
    } = places("publish-absent");
    let input: Vec<u8> = (0..300_000u32).map(|at| (at % 251) as u8).collect();
    for (mask, expected) in [(0o027, 0o640), (0o000, 0o666), (0o077, 0o600)] {
        let published = replaced(&input[..], &file, &beside, || Ok(mask));
        assert_eq!(published, Ok(()), "{mask:o}");
        assert!(fs::read(&file).unwrap() == input, "{mask:o}");
        assert_eq!(mode(&file), expected, "{mask:o}");
        assert_eq!(names(&beside), [""; 0], "{mask:o}");
        fs::remove_file(&file).unwrap();
    }
    assert_eq!(replaced(&b""[..], &file, &beside, || Ok(0o022)), Ok(()));
    assert_eq!(fs::read(&file).unwrap(), b"");
    assert_eq!(names(file.parent().unwrap()), ["file"]);
}

#[test]
fn a_standing_file_is_replaced_by_a_rename_and_gives_the_new_file_its_mode() {
    let Places {
        file,
        beside,
        _scratch,
    } = places("publish-standing");
    for standing in [0o640, 0o444, 0o755] {
        fs::write(&file, "old\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(standing)).unwrap();
        let old = fs::metadata(&file).unwrap().ino();
        let mut held = fs::File::open(&file).unwrap();
        assert_eq!(replaced(&b"new\n"[..], &file, &beside, unread), Ok(()));
        assert_eq!(fs::read_to_string(&file).unwrap(), "new\n", "{standing:o}");
        assert_eq!(mode(&file), standing, "{standing:o}");
        assert_ne!(fs::metadata(&file).unwrap().ino(), old, "{standing:o}");
        let mut kept = String::new();
        held.read_to_string(&mut kept).unwrap();
        assert_eq!(kept, "old\n", "the descriptor of the replaced file");
        assert_eq!(names(&beside), [""; 0], "{standing:o}");
        fs::remove_file(&file).unwrap();
    }
}

struct Looking<'a> {
    given: &'a [u8],
    beside: &'a Path,
    file: &'a Path,
    seen: Vec<(Vec<String>, u32, Vec<u8>)>,
}

impl Read for Looking<'_> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        let new = names(self.beside);
        let private = new.first().map_or(0, |name| mode(&self.beside.join(name)));
        self.seen.push((new, private, fs::read(self.file)?));
        let taken = self.given.len().min(block.len());
        block[..taken].copy_from_slice(&self.given[..taken]);
        self.given = &self.given[taken..];
        Ok(taken)
    }
}

#[test]
fn the_input_goes_to_one_new_file_of_the_directory_while_the_file_stands_as_it_stood() {
    let Places {
        file,
        beside,
        _scratch,
    } = places("publish-beside");
    fs::write(&file, "old\n").unwrap();
    let mut looking = Looking {
        given: b"new\n",
        beside: &beside,
        file: &file,
        seen: Vec::new(),
    };
    assert_eq!(replaced(&mut looking, &file, &beside, unread), Ok(()));
    assert!(looking.seen.len() >= 2, "{:?}", looking.seen);
    let prefix = std::str::from_utf8(NEW_FILE_PREFIX).unwrap();
    for (new, private, standing) in &looking.seen {
        let [name] = &new[..] else {
            panic!("the directory holds {new:?} during the write");
        };
        let letters = name.strip_prefix(prefix).expect(name);
        assert_eq!(letters.len(), 8, "{name}");
        assert_eq!(private & 0o177, 0, "{name}: {private:o}");
        assert_eq!(standing, b"old\n", "the file during the write");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
    assert_eq!(names(&beside), [""; 0]);
    assert_eq!(names(file.parent().unwrap()), ["file"]);
}

#[test]
fn a_link_at_the_file_is_replaced_and_its_target_keeps_its_bytes() {
    let Places {
        file,
        beside,
        _scratch,
    } = places("publish-link");
    let target = beside.join("target");
    fs::write(&target, "target\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o604)).unwrap();
    symlink(&target, &file).unwrap();
    assert_eq!(replaced(&b"new\n"[..], &file, &beside, unread), Ok(()));
    assert!(fs::symlink_metadata(&file).unwrap().is_file());
    assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
    assert_eq!(mode(&file), 0o604);
    assert_eq!(fs::read_to_string(&target).unwrap(), "target\n");
    assert_eq!(names(&beside), ["target"]);
}

#[test]
fn a_taken_name_is_refused_and_left_as_it_stands() {
    let Places {
        file,
        beside,
        _scratch,
    } = places("publish-taken");
    fs::write(&file, "old\n").unwrap();
    let link = beside.join(".written.aaaaaaaa");
    symlink(&file, &link).unwrap();
    let plain = beside.join(".written.bbbbbbbb");
    fs::write(&plain, "plain\n").unwrap();
    for taken in [&link, &plain] {
        let refused = created(taken).map(drop).map_err(|error| error.kind());
        assert_eq!(refused, Err(io::ErrorKind::AlreadyExists));
    }
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&file).unwrap(), "old\n");
    assert_eq!(fs::read_to_string(&plain).unwrap(), "plain\n");
}

#[test]
fn each_refusal_leaves_the_file_as_it_stood_and_no_new_file_in_the_directory() {
    let Places {
        file,
        beside,
        _scratch,
    } = places("publish-refusals");
    let kept = file.parent().unwrap();
    fs::write(&file, "old\n").unwrap();
    let old = fs::metadata(&file).unwrap().ino();
    let shown = file.display();
    let cut = Cut {
        given: b"twenty bytes of input",
    };
    assert_eq!(
        replaced(cut, &file, &beside, unread),
        Err(format!(
            "{shown} cannot be written: reading standard input failed: cut"
        ))
    );
    let absent = beside.join("absent");
    let unmade = replaced(&b"new\n"[..], &file, &absent, unread).unwrap_err();
    let head = format!("a file in {} cannot be made: ", absent.display());
    assert!(unmade.starts_with(&head), "{unmade}");
    let under = file.join("under");
    let unknown = replaced(&b"new\n"[..], &under, &beside, unread).unwrap_err();
    let head = format!("the mode of {} cannot be read: ", under.display());
    assert!(unknown.starts_with(&head), "{unknown}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "old\n");
    assert_eq!(fs::metadata(&file).unwrap().ino(), old);
    assert_eq!(names(kept), ["file"]);
    let fresh = kept.join("fresh");
    assert_eq!(
        replaced(&b"new\n"[..], &fresh, &beside, unread),
        Err("the umask cannot be read: unread".to_owned())
    );
    assert_eq!(names(kept), ["file"]);
    let occupied = kept.join("occupied");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("entry"), "entry\n").unwrap();
    let standing = replaced(&b"new\n"[..], &occupied, &beside, unread).unwrap_err();
    let head = format!("{} cannot be replaced: ", occupied.display());
    assert!(standing.starts_with(&head), "{standing}");
    assert_eq!(names(&occupied), ["entry"]);
    assert_eq!(names(&beside), [""; 0]);
}
