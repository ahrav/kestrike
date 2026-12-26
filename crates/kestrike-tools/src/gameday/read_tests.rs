//! Each row's expected result is the judge's at the base under Python 3.9.25 for the same call: the read
//! of the row's name with its size limit, in the open directory or not, with or without the sync. A file
//! read with the sync stands in a directory whose file system serves `O_DIRECT`.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::{ReadError, SyncSteps, closed, read_file, read_file_with, read_sized};
use crate::gameday::constants::{DIRECT_BLOCK, FILE_LIMIT};
use crate::gameday::test_support::within_deadline;
use crate::paths::tests::Scratch;
use crate::text::Text;

/// A test that relaunches itself sets `SCRATCH_PARENT` to the scratch parent it expects the child
/// to select.
const SCRATCH_PARENT: &str = "KESTRIKE_GAMEDAY_READ_PARENT";

/// A scratch directory of mode 0700 under a fresh name, in the first of the temporary directory and
/// `gameday-read` beside the test executable's directory in Cargo's build tree that [`served`]
/// returns. Where `served` returns an error, an exhausted search or a flag error that ends the
/// search early, every case that asks for a scratch directory fails with that error's message.
/// When `SCRATCH_PARENT` is set, `direct_scratch` requires an exact path match.
fn direct_scratch(label: &str) -> Scratch {
    static PARENT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let parent = PARENT.get_or_init(|| {
        let exe =
            std::env::current_exe().map_err(|error| format!("the test executable: {error}"))?;
        let own = exe
            .parent()
            .and_then(Path::parent)
            .unwrap_or(&exe)
            .join("gameday-read");
        served(&[std::env::temp_dir(), own], |_, file| super::direct(file))
            .map_err(|ended| ended.to_string())
    });
    let parent = parent
        .as_ref()
        .unwrap_or_else(|message| panic!("{message}"));
    if let Some(expected) = std::env::var_os(SCRATCH_PARENT) {
        assert_eq!(
            parent.as_os_str(),
            expected,
            "the scratch directories stand in the directory the case names"
        );
    }
    Scratch::under(parent, label)
}

/// [`served`] distinguishes an exhausted search from a flag error that stops the search early.
#[derive(Debug)]
enum Unserved {
    /// The search skipped every directory. The message names them all and gives each with its
    /// cause: it takes no file, or its file system refuses the flag.
    Exhausted(String),
    /// The change of flags on an unnamed file of this directory failed with an error other than
    /// `EINVAL`. `EINVAL` alone is a file system's refusal of the flag, so the search ends at
    /// any other error.
    Flag(PathBuf, io::Error),
}

impl fmt::Display for Unserved {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exhausted(message) => formatter.write_str(message),
            Self::Flag(directory, error) => write!(
                formatter,
                "the change of flags that sets O_DIRECT on a file of {} fails: {error}",
                directory.display()
            ),
        }
    }
}

/// `served` returns the resolved path of the first of `tried` in which an unnamed file opens and
/// `flag` passes on it. Before resolving the path and opening the file, the search requests mode
/// 0700 when creating missing directories. `flag` gets the resolved path and the open file; a
/// synced read sets `O_DIRECT` with [`super::direct`]. The search skips a directory for one of two
/// causes: directory creation, path resolution or the unnamed-file open fails, or `flag` fails with
/// `EINVAL`, the error by which a file system refuses `O_DIRECT`.
///
/// # Errors
///
/// [`Unserved::Exhausted`] where the search skipped every directory. [`Unserved::Flag`] at the
/// first failure of `flag` with another error; the search stops before trying the next directory.
fn served(
    tried: &[PathBuf],
    flag: impl Fn(&Path, &File) -> io::Result<()>,
) -> Result<PathBuf, Unserved> {
    let unnamed = |directory: &Path| {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        let resolved = directory.canonicalize()?;
        let file = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_TMPFILE)
            .open(&resolved)?;
        Ok::<_, io::Error>((resolved, file))
    };
    let mut skipped = Vec::new();
    for directory in tried {
        let shown = directory.display();
        match unnamed(directory) {
            Err(error) => skipped.push(format!("{shown} takes no file ({error})")),
            Ok((resolved, file)) => match flag(&resolved, &file) {
                Ok(()) => return Ok(resolved),
                Err(error) if error.raw_os_error() == Some(libc::EINVAL) => {
                    skipped.push(format!("{shown}'s file system refuses the flag ({error})"));
                }
                Err(error) => return Err(Unserved::Flag(directory.clone(), error)),
            },
        }
    }
    let named: Vec<String> = tried
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Err(Unserved::Exhausted(format!(
        "none of {} takes a file with O_DIRECT set, which a synced read needs to pass the page \
         cache: {}. Run these cases with one of them writable and on a disk file system, or on \
         tmpfs from Linux 6.6 on",
        named.join(", "),
        skipped.join("; ")
    )))
}

/// Python's `repr` of bytes that are printable ASCII.
fn repr(bytes: &[u8]) -> String {
    format!("b'{}'", String::from_utf8(bytes.to_vec()).expect("ASCII"))
}

/// A name, the size limit, whether the name is read in the open directory, whether to sync, and the
/// judge's result.
type Row = (
    &'static str,
    u64,
    bool,
    bool,
    Result<&'static str, &'static str>,
);

/// `/proc/self/mem` is a regular file of size 0 whose read at offset 0 fails, so it reaches the read's
/// refusal with and without the sync. A named pipe with no writer is read under a deadline, so an open that
/// waits for a writer fails the row.
#[test]
fn read_file_reads_a_regular_file_and_refuses_every_other_input() {
    let scratch = direct_scratch("gameday-read");
    let top = &scratch.0;
    fs::write(top.join("a"), "abcd").expect("written");
    symlink("a", top.join("link")).expect("linked");
    fs::create_dir(top.join("dir")).expect("made");
    let made = Command::new("mkfifo").arg(top.join("fifo")).status();
    assert!(made.expect("mkfifo starts").success(), "the fifo is made");
    let dir = File::open(top).expect("the directory opens");
    #[rustfmt::skip]
    let rows: &[Row] = &[
    (r#"a"#, 4, false, false, Ok(r#"b'abcd'"#)),
    (r#"a"#, 3, false, false, Err(r#"x holds more than 3 bytes"#)),
    (r#"absent"#, 4, false, false, Err(r#"x cannot be read: No such file or directory"#)),
    (r#"link"#, 4, false, false, Err(r#"x cannot be read: Too many levels of symbolic links"#)),
    (r#"dir"#, 4, false, false, Err(r#"x is no regular file"#)),
    (r#"/proc/self/status"#, 67108864, false, false, Err(r#"x grew while it was read"#)),
    (r#"a"#, 4, true, false, Ok(r#"b'abcd'"#)),
    (r#"a"#, 4, false, true, Ok(r#"b'abcd'"#)),
    (r#"absent"#, 4, true, false, Err(r#"x cannot be read: No such file or directory"#)),
        (r#"/proc/self/mem"#, 4, false, false, Err(r#"x cannot be read: Input/output error"#)),
        (r#"/proc/self/mem"#, 4, false, true, Err(r#"x cannot be read and synced: Input/output error; storage may not hold its bytes, so write it again from its source before another seal"#)),
    ];
    for &(name, limit, at, sync, expected) in rows {
        let path = if name.starts_with('/') || at {
            Path::new(name).to_path_buf()
        } else {
            top.join(name)
        };
        let found = read_file(
            &path,
            at.then(|| dir.as_fd()),
            &Text::from("x"),
            limit,
            sync,
        )
        .map(|bytes| repr(&bytes))
        .map_err(|error| match error {
            ReadError::Refused(refusal) => refusal.to_string(),
            ReadError::Nul => "a NUL byte".to_owned(),
            ReadError::Closed(reason) => format!("a failed close: {reason}"),
        });
        let expected = expected.map(str::to_owned).map_err(str::to_owned);
        assert_eq!(
            found, expected,
            "read_file({name:?}, limit {limit}, in the directory {at}, sync {sync})"
        );
    }
    let fifo = top.join("fifo");
    let found = within_deadline("read_file of a named pipe with no writer", move || {
        read_file(&fifo, None, &Text::from("x"), 4, false)
    });
    assert_eq!(
        found,
        Err(ReadError::Refused(super::Refusal::new(Text::from(
            "x is no regular file"
        )))),
        "read_file('fifo', 'x')"
    );
    let absolute = read_file(
        &top.join("a"),
        Some(dir.as_fd()),
        &Text::from("x"),
        4,
        false,
    );
    assert_eq!(
        absolute,
        Ok(b"abcd".to_vec()),
        "an absolute path stands for itself"
    );
    let empty = read_file(Path::new(""), Some(dir.as_fd()), &Text::from("x"), 4, false);
    assert_eq!(
        empty.map_err(|error| format!("{error:?}")),
        Err(format!(
            "{:?}",
            ReadError::Refused(super::Refusal::new(Text::from(
                "x cannot be read: No such file or directory"
            )))
        )),
        "read_file('', 'x', dir_fd=fd)"
    );
    let nul = read_file(
        Path::new(OsStr::from_bytes(b"a\0b")),
        None,
        &Text::from("x"),
        4,
        false,
    );
    assert_eq!(nul, Err(ReadError::Nul));
}

/// The judge's self-test case of the same name: a file whose size passes the limit is refused with the
/// size's sentence, a file that reads longer than its size (a file of `/proc`, whose size reads 0) is
/// refused with the growth's sentence, which comes before the sync's, and a regular file within the limit
/// is read and synced. These rows observe the refusals and their order; the rows of
/// `a_sync_follows_a_whole_read_and_its_failure_names_the_sync` observe the sync itself.
#[test]
fn a_file_past_the_limit_is_refused_before_it_is_read_and_one_that_grows_before_it_is_synced() {
    let scratch = direct_scratch("gameday-big");
    let path = scratch.0.join("big.json");
    fs::write(&path, "12345").expect("written");
    let big = Text::from("big");
    let refused = |result: Result<Vec<u8>, ReadError>| match result {
        Err(ReadError::Refused(refusal)) => refusal.to_string(),
        other => panic!("{other:?} is a refusal"),
    };
    assert_eq!(
        refused(read_file(&path, None, &big, 4, true)),
        "big holds more than 4 bytes"
    );
    let status = read_file(Path::new("/proc/self/status"), None, &big, FILE_LIMIT, true);
    assert_eq!(refused(status), "big grew while it was read");
    assert_eq!(
        read_file(&path, None, &big, FILE_LIMIT, true),
        Ok(b"12345".to_vec())
    );
}

#[test]
fn a_sync_follows_a_whole_read_and_its_failure_names_the_sync() {
    let held = fs::read("/proc/self/cmdline").expect("the command line reads");
    let size = u64::try_from(held.len()).expect("a length fits a u64");
    let file = File::open("/proc/self/cmdline").expect("the command line opens");
    let what = Text::from("x");
    let read = read_sized(&file, size, &what, None).map_err(|refusal| refusal.to_string());
    assert_eq!(read, Ok(held), "the bytes of the command line");
    let file = File::open("/proc/self/cmdline").expect("the command line opens");
    let synced = Cell::new(false);
    let sync = |file: &File| {
        synced.set(true);
        file.sync_all()
    };
    let after = SyncSteps {
        sync: &sync,
        direct: &|_| panic!("the flag is set after a failed sync"),
        read_at: &|_, _, _| panic!("a read past the cache follows a failed sync"),
    };
    assert_eq!(
        read_sized(&file, size, &what, Some(&after)).map_err(|refusal| refusal.to_string()),
        Err("x cannot be read and synced: Invalid argument; its file system serves no read past the \
             page cache (O_DIRECT), so seal the evidence on one that does"
            .to_owned())
    );
    assert!(synced.get(), "the system's sync ran");
}

#[test]
fn a_read_that_ends_ahead_of_the_measured_size_is_refused_ahead_of_the_sync() {
    let scratch = direct_scratch("gameday-shrunk");
    let path = scratch.0.join("short.json");
    fs::write(&path, "12345").expect("written");
    let what = Text::from("short");
    let unreached = SyncSteps {
        sync: &|_| panic!("a sync follows a short read"),
        direct: &|_| panic!("the flag is set after a short read"),
        read_at: &|_, _, _| panic!("a read past the cache follows a short read"),
    };
    let read = |size: u64, sync: Option<&SyncSteps<'_>>| {
        let file = File::open(&path).expect("the file opens");
        read_sized(&file, size, &what, sync).map_err(|refusal| refusal.to_string())
    };
    for sync in [None, Some(&unreached)] {
        assert_eq!(
            read(6, sync),
            Err("short shrank while it was read".to_owned())
        );
    }
    assert_eq!(read(5, None), Ok(b"12345".to_vec()));
}

/// A failed close stands in place of the read's outcome, a refusal included; a close that succeeds keeps
/// it.
#[test]
fn a_failed_close_stands_in_place_of_every_outcome() {
    let failed = || Err(std::io::Error::from_raw_os_error(libc::EIO));
    let refusal = super::Refusal::new(Text::from("x is no regular file"));
    assert_eq!(
        closed(Ok(b"abcd".to_vec()), failed()),
        Err(ReadError::Closed("Input/output error".to_owned()))
    );
    assert_eq!(
        closed(Err(refusal.clone()), failed()),
        Err(ReadError::Closed("Input/output error".to_owned()))
    );
    assert_eq!(closed(Ok(b"abcd".to_vec()), Ok(())), Ok(b"abcd".to_vec()));
    assert_eq!(
        closed(Err(refusal.clone()), Ok(())),
        Err(ReadError::Refused(refusal))
    );
}

/// Whether the status flags of the open file hold `O_DIRECT`, read from `/proc/self/fdinfo`.
fn o_direct(file: &File) -> bool {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))
        .expect("the descriptor's record reads");
    let flags = info
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .map(|flags| i32::from_str_radix(flags.trim(), 8).expect("the flags are octal"))
        .expect("the record holds the flags");
    flags & libc::O_DIRECT != 0
}

/// Another thread can close a descriptor between the listing and its lookup, which then finds no
/// entry.
fn naming(path: &Path) -> usize {
    let path = path.canonicalize().expect("the file resolves");
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| {
            let entry = entry.expect("the descriptors list");
            match fs::read_link(entry.path()) {
                Ok(target) => Some(target),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => None,
                Err(error) => panic!("{}: {error}", entry.path().display()),
            }
        })
        .filter(|target| *target == path)
        .count()
}

/// One read past the cache: `O_DIRECT` among the descriptor's flags, the offset, and the buffer's
/// length modulo the page.
type Call = (bool, u64, usize);

/// A read past the cache of a file whose storage holds `held`, at most `step` bytes a call, each call
/// logged into `calls`.
fn storage<'a>(
    held: &'a [u8],
    step: usize,
    page: usize,
    calls: &'a RefCell<Vec<Call>>,
) -> impl Fn(&File, &mut [u8], u64) -> io::Result<usize> + 'a {
    move |file, buffer, offset| {
        calls
            .borrow_mut()
            .push((o_direct(file), offset, buffer.len() % page));
        let start = usize::try_from(offset).expect("an offset fits a usize");
        let part = held.get(start..).unwrap_or_default();
        let part = &part[..part.len().min(step).min(buffer.len())];
        buffer[..part.len()].copy_from_slice(part);
        Ok(part.len())
    }
}

/// The judge's self-test case of the same name. Sizes on each side of a page and of the buffer's length
/// are read back through the file system's own read past the page cache. Through stand-ins for the
/// steps the read takes: a read that ends on a page boundary is followed by the next at the offset it
/// reached, up to the end of the file, each with `O_DIRECT` set and a buffer of whole pages; storage
/// that holds fewer bytes, more, one other byte or none, and a file cut or grown between the two reads,
/// read back other bytes; an interrupted read is taken again; a refused flag and a refused read past the
/// cache name the file system, and a read that fails past the first names storage. Once each read
/// returns, no descriptor names the file; the control holds one open and finds it.
#[test]
fn a_synced_file_is_returned_only_when_a_read_past_the_page_cache_returns_its_bytes() {
    let page = super::page_size().expect("the page size reads");
    let scratch = direct_scratch("gameday-direct");
    let path = scratch.0.join("rows.jsonl");
    let rows = Text::from("rows");
    for size in [
        0,
        1,
        page - 1,
        page,
        page + 1,
        DIRECT_BLOCK,
        DIRECT_BLOCK + 1,
        3 * page,
    ] {
        let data: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
        fs::write(&path, &data).expect("the rows are written");
        let read = read_file(&path, None, &rows, FILE_LIMIT, true);
        assert_eq!(read, Ok(data), "{size} bytes");
    }
    let data: Vec<u8> = (0..3 * page).map(|at| (at % 251) as u8).collect();
    fs::write(&path, &data).expect("the rows are written");
    let sync = |file: &File| file.sync_all();
    let pread = |file: &File, buffer: &mut [u8], offset| file.read_at(buffer, offset);
    let read = |steps: &SyncSteps<'_>| {
        read_file_with(&path, None, &rows, FILE_LIMIT, Some(steps)).map_err(|error| match error {
            ReadError::Refused(refusal) => refusal.to_string(),
            other => format!("{other:?}"),
        })
    };
    let calls = RefCell::new(Vec::new());
    let whole = storage(&data, page, page, &calls);
    assert_eq!(read(&SyncSteps::new(&sync, &whole)), Ok(data.clone()));
    let offsets = (0..4).map(|n| (true, n * u64::try_from(page).expect("a page fits"), 0));
    assert_eq!(calls.take(), offsets.collect::<Vec<_>>());
    let back = "rows reads back other bytes after its sync, so storage may not hold the bytes \
                written: write it again from its source before another seal";
    let mut longer = data.clone();
    longer.push(b'x');
    let mut other = data.clone();
    other[page] = b'x';
    for held in [&data[..data.len() - 1], &longer, &other, &[][..]] {
        let stand_in = storage(held, held.len() + 1, page, &calls);
        let found = read(&SyncSteps::new(&sync, &stand_in));
        assert_eq!(
            found,
            Err(back.to_owned()),
            "storage of {} bytes",
            held.len()
        );
    }
    calls.take();
    let later = storage(&other, page, page, &calls);
    assert_eq!(read(&SyncSteps::new(&sync, &later)), Err(back.to_owned()));
    let reached = [0, page].map(|at| (true, u64::try_from(at).expect("a page fits"), 0));
    assert_eq!(calls.take(), reached, "the second page differs");
    let replaced = |file: &File| {
        file.sync_all()?;
        let other_path = scratch.0.join("other.jsonl");
        fs::write(&other_path, &other)?;
        fs::rename(&other_path, &path)
    };
    let flagged = Cell::new(0);
    let same = |file: &File, buffer: &mut [u8], offset| {
        flagged.set(flagged.get() + usize::from(o_direct(file)));
        file.read_at(buffer, offset)
    };
    let found = read(&SyncSteps::new(&replaced, &same));
    assert_eq!(
        found,
        Ok(data.clone()),
        "the read past the cache keeps the open file"
    );
    assert!(flagged.get() > 0, "the open file is read with O_DIRECT");
    assert_eq!(
        fs::read(&path).expect("the path reads"),
        other,
        "the path names another file"
    );
    fs::write(&path, &data).expect("the rows are written again");
    let length = u64::try_from(data.len()).expect("a length fits");
    for (change, label) in [(length - 1, "cut"), (length + 1, "grown")] {
        let changed = |file: &File| {
            file.sync_all()?;
            OpenOptions::new().write(true).open(&path)?.set_len(change)
        };
        let found = read(&SyncSteps::new(&changed, &pread));
        assert_eq!(
            found,
            Err(back.to_owned()),
            "a file {label} after its first read"
        );
        fs::write(&path, &data).expect("the rows are written again");
    }
    let interrupted = Cell::new(false);
    let once = |file: &File, buffer: &mut [u8], offset| {
        if interrupted.replace(true) {
            file.read_at(buffer, offset)
        } else {
            Err(io::Error::from_raw_os_error(libc::EINTR))
        }
    };
    assert_eq!(read(&SyncSteps::new(&sync, &once)), Ok(data.clone()));
    let refused = || io::Error::from_raw_os_error(libc::EINVAL);
    let no_flag = SyncSteps {
        sync: &sync,
        direct: &|_| Err(refused()),
        read_at: &pread,
    };
    let unread = |_: &File, _: &mut [u8], _| Err(refused());
    let no_read = SyncSteps::new(&sync, &unread);
    let cause = "rows cannot be read and synced: Invalid argument; its file system serves no read \
                 past the page cache (O_DIRECT), so seal the evidence on one that does";
    for (steps, label) in [(&no_flag, "the flag"), (&no_read, "the read")] {
        assert_eq!(read(steps), Err(cause.to_owned()), "{label} refused");
    }
    let failing = |file: &File, buffer: &mut [u8], offset| {
        if offset > 0 {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        file.read_at(&mut buffer[..page], offset)
    };
    assert_eq!(
        read(&SyncSteps::new(&sync, &failing)),
        Err(
            "rows cannot be read and synced: Input/output error; storage may not hold its bytes, \
             so write it again from its source before another seal"
                .to_owned()
        )
    );
    let big: Vec<u8> = (0..DIRECT_BLOCK + page)
        .map(|at| (at % 251) as u8)
        .collect();
    fs::write(&path, &big).expect("the rows are written");
    let over = |file: &File, buffer: &mut [u8], offset| {
        file.read_at(buffer, offset)?;
        Ok(buffer.len() + 1)
    };
    let found = read(&SyncSteps::new(&sync, &over));
    assert_eq!(found, Err(back.to_owned()), "a count past the buffer");
    fs::write(&path, &data).expect("the rows are written again");
    let held = File::open(&path).expect("the rows open");
    assert_eq!(naming(&path), 1, "the control's descriptor names the file");
    drop(held);
    assert_eq!(naming(&path), 0, "no read leaves a descriptor of the file");
}

fn mapping_at(address: usize) -> Option<String> {
    let maps = fs::read_to_string("/proc/self/maps").expect("the mappings read");
    maps.lines().find_map(|line| {
        let (range, rest) = line.split_once(' ')?;
        let start = usize::from_str_radix(range.split_once('-')?.0, 16).ok()?;
        (start == address).then(|| rest.to_owned())
    })
}

/// The inode field in `/proc/self/maps` lets the test distinguish reuse of the same address by a
/// mapping with a different inode.
#[test]
fn the_buffer_is_unmapped_on_every_way_out() {
    let page = super::page_size().expect("the page size reads");
    let seen = RefCell::new(Vec::new());
    let live = |block: &mut [u8]| {
        let address = block.as_ptr() as usize;
        assert_eq!((block.len(), address % page), (DIRECT_BLOCK, 0));
        let line = mapping_at(address).expect("the mapping stands while the body runs");
        assert!(line.starts_with("rw-s"), "{line}");
        seen.borrow_mut().push((address, line));
    };
    let returned = super::mapped(|block| {
        live(block);
        Ok(())
    });
    assert_eq!(returned.ok(), Some(()));
    let failed = super::mapped(|block| -> io::Result<()> {
        live(block);
        Err(io::Error::from_raw_os_error(libc::EIO))
    });
    assert_eq!(
        failed.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO))
    );
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::mapped(|block| -> io::Result<()> {
            live(block);
            panic!("the body unwinds")
        })
    }));
    assert!(
        unwound.is_err(),
        "the body's panic unwinds out of the mapping"
    );
    let seen = seen.take();
    assert_eq!(seen.len(), 3, "each body ran");
    for (address, line) in seen {
        assert_ne!(mapping_at(address), Some(line), "the mapping is gone");
    }
}

#[test]
fn naming_counts_while_a_descriptor_names_a_path_past_the_limit() {
    let top = Scratch::new("gameday-read-naming-deep");
    let moved = top.0.join("moved");
    fs::create_dir(&moved).expect("the directory is made");
    let held = File::create(moved.join("f".repeat(200))).expect("the deep file is made");
    let mut deep = top.0.join("deep");
    fs::create_dir(&deep).expect("the directory is made");
    while deep.as_os_str().len() < 4090 - 202 {
        deep.push("d".repeat(200));
        fs::create_dir(&deep).expect("the directory is made");
    }
    deep.push("e".repeat(4090 - deep.as_os_str().len() - 1));
    fs::rename(&moved, &deep).expect("the directory moves");
    let link = format!("/proc/self/fd/{}", held.as_raw_fd());
    let long = fs::read_link(link).map_err(|error| error.raw_os_error());
    assert_eq!(long, Err(Some(libc::ENAMETOOLONG)));
    let path = top.0.join("short");
    fs::write(&path, b"x").expect("the short file is written");
    let short = File::open(&path).expect("the short file opens");
    assert_eq!(naming(&path), 1, "the open descriptor names the file");
    drop(short);
    assert_eq!(naming(&path), 0, "the closed descriptor names nothing");
    drop(held);
}

#[test]
fn the_synced_read_cases_pass_under_a_temporary_directory_reached_through_a_link() {
    let scratch = direct_scratch("gameday-read-linked");
    let (real, link) = (scratch.0.join("real"), scratch.0.join("link"));
    fs::create_dir(&real).expect("the directory is made");
    symlink(&real, &link).expect("linked");
    let child = Command::new(std::env::current_exe().expect("the test executable"))
        .args([
            "--exact",
            "gameday::read::tests::read_file_reads_a_regular_file_and_refuses_every_other_input",
            "gameday::read::tests::a_synced_file_is_returned_only_when_a_read_past_the_page_cache_returns_its_bytes",
        ])
        .args(["--test-threads=1", "-q"])
        .env("TMPDIR", &link)
        .env(
            SCRATCH_PARENT,
            real.canonicalize().expect("the directory resolves"),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the child starts");
    let said = String::from_utf8_lossy(&child.stdout) + String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success() && said.contains("2 passed"),
        "the two cases pass under the linked directory: {said}"
    );
}

/// The flag-change stub returns the listed fault for each listed directory and succeeds elsewhere.
/// A fault of `None` is an error with no OS code.
fn failing(faults: Vec<(PathBuf, Option<i32>)>) -> impl Fn(&Path, &File) -> io::Result<()> {
    move |directory: &Path, _: &File| match faults.iter().find(|(path, _)| directory == path) {
        Some((_, fault)) => Err(fault_error(*fault)),
        None => Ok(()),
    }
}

fn fault_error(fault: Option<i32>) -> io::Error {
    fault.map_or_else(
        || io::Error::other("a fault with no system code"),
        io::Error::from_raw_os_error,
    )
}

/// `ending` formats the expected exhausted-search message for directories `named` and causes
/// `skipped`.
fn ending(named: &str, skipped: &str) -> String {
    format!(
        "none of {named} takes a file with O_DIRECT set, which a synced read needs to pass the \
         page cache: {skipped}. Run these cases with one of them writable and on a disk file \
         system, or on tmpfs from Linux 6.6 on"
    )
}

fn shown(found: Result<PathBuf, Unserved>) -> Result<PathBuf, String> {
    found.map_err(|ended| ended.to_string())
}

fn group_and_other_bits(directory: &Path) -> u32 {
    let status = fs::metadata(directory).expect("the directory's status reads");
    status.permissions().mode() & 0o077
}

/// The stub returns `EINVAL` for both directories, as tmpfs did before Linux 6.6.
#[test]
fn directories_whose_file_system_refuses_the_flag_are_each_named_with_that_cause() {
    let scratch = direct_scratch("gameday-refused");
    let (one, other) = (scratch.0.join("one"), scratch.0.join("deep/other"));
    let tried = [one.clone(), other.clone()];
    let einval = Some(libc::EINVAL);
    let ended = served(
        &tried,
        failing(vec![(one.clone(), einval), (other.clone(), einval)]),
    );
    let refused = io::Error::from_raw_os_error(libc::EINVAL);
    let (one, other) = (one.display(), other.display());
    let named = ending(
        &format!("{one}, {other}"),
        &format!(
            "{one}'s file system refuses the flag ({refused}); {other}'s file system refuses the \
             flag ({refused})"
        ),
    );
    assert_eq!(shown(ended), Err(named));
}

/// The regular file at `missing`'s parent prevents directory creation, and the stub returns
/// `EINVAL` for `refusing`.
#[test]
fn a_directory_that_takes_no_file_is_skipped_for_a_later_one_that_serves() {
    let scratch = direct_scratch("gameday-no-file");
    let file = scratch.0.join("file");
    fs::write(&file, b"").expect("the file is written");
    let missing = file.join("missing");
    let (refusing, last) = (scratch.0.join("refusing"), scratch.0.join("deep/last"));
    let tried = [missing.clone(), refusing.clone(), last.clone()];
    let found = served(
        &tried,
        failing(vec![(refusing.clone(), Some(libc::EINVAL))]),
    );
    assert_eq!(shown(found), Ok(last.clone()));
    assert!(!missing.exists() && refusing.is_dir() && last.is_dir());
    for made in [&refusing, &last, &scratch.0.join("deep")] {
        assert_eq!(group_and_other_bits(made), 0, "{}", made.display());
    }
}

/// The test uses the host's `O_TMPFILE` open error for `/proc` as the expected error text: `/proc`
/// exists, so the open supplies its error. The path `taken` points to a regular file, so directory
/// creation returns `EEXIST`, and a regular file in the parent position accounts for `ENOTDIR` on
/// `below`.
#[test]
fn the_ending_gives_each_skipped_directory_with_its_cause_and_its_errors_text() {
    let scratch = direct_scratch("gameday-causes");
    let closed = PathBuf::from("/proc");
    let unopened = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(&closed)
        .expect_err("/proc takes no unnamed file");
    let taken = scratch.0.join("file");
    fs::write(&taken, b"").expect("the file is written");
    let refusing = scratch.0.join("refusing");
    let below = taken.join("below");
    let tried = [
        closed.clone(),
        taken.clone(),
        refusing.clone(),
        below.clone(),
    ];
    let ended = served(
        &tried,
        failing(vec![(refusing.clone(), Some(libc::EINVAL))]),
    );
    let error = io::Error::from_raw_os_error;
    let (exists, refused, no_directory) = (
        error(libc::EEXIST),
        error(libc::EINVAL),
        error(libc::ENOTDIR),
    );
    let (taken, refusing, below) = (taken.display(), refusing.display(), below.display());
    let named = ending(
        &format!("/proc, {taken}, {refusing}, {below}"),
        &format!(
            "/proc takes no file ({unopened}); {taken} takes no file ({exists}); {refusing}'s \
             file system refuses the flag ({refused}); {below} takes no file ({no_directory})"
        ),
    );
    assert_eq!(shown(ended), Err(named));
}

/// The initial `EINVAL` tests whether the search preserves a later flag-change error after
/// skipping a directory. The `EOPNOTSUPP` case distinguishes an unsupported operation from the
/// skippable `EINVAL`; the final case checks that an error without an OS code also ends the
/// search. The `EINVAL` control confirms that the same search can reach `next`.
#[test]
fn a_change_of_flags_that_fails_with_another_error_than_einval_ends_the_search_as_itself() {
    let scratch = direct_scratch("gameday-flag-error");
    for (row, fault) in [Some(libc::EPERM), Some(libc::EOPNOTSUPP), None]
        .into_iter()
        .enumerate()
    {
        let top = scratch.0.join(row.to_string());
        let (skipped, failed, next) = (top.join("skipped"), top.join("failed"), top.join("next"));
        let tried = [skipped.clone(), failed.clone(), next.clone()];
        let refused = (skipped.clone(), Some(libc::EINVAL));
        let ended = served(
            &tried,
            failing(vec![refused.clone(), (failed.clone(), fault)]),
        );
        assert!(
            matches!(
                &ended,
                Err(Unserved::Flag(at, error)) if *at == failed && error.raw_os_error() == fault
            ),
            "{ended:?}"
        );
        assert_eq!(
            shown(ended),
            Err(format!(
                "the change of flags that sets O_DIRECT on a file of {} fails: {}",
                failed.display(),
                fault_error(fault)
            ))
        );
        assert!(skipped.is_dir(), "the search skipped the first directory");
        assert!(!next.exists(), "the search ends at the error");

        let einval = (failed.clone(), Some(libc::EINVAL));
        let found = served(&tried, failing(vec![refused, einval]));
        assert_eq!(shown(found), Ok(next.clone()));
        assert!(next.is_dir(), "with EINVAL the search goes on");
    }
}

/// The test requires a readable `/proc/self/status` on procfs, where setting `O_DIRECT` returns
/// `EINVAL`.
#[test]
fn the_real_change_of_flags_reports_a_refusing_file_system_as_einval() {
    let status = File::open("/proc/self/status").expect("the status file opens");
    let refused = super::direct(&status).expect_err("procfs refuses O_DIRECT");
    assert_eq!(refused.raw_os_error(), Some(libc::EINVAL), "{refused}");
    assert!(!o_direct(&status));
}
