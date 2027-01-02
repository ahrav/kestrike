//! A retained refusal record's name ends in a digest. The alias check finds it and its staging file by prefix and
//! matches each by device and inode: a receipt that names or links one is refused and the record keeps its bytes,
//! and a receipt that is another file beside one opens.

use std::fs;
use std::io::{BufRead, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use super::super::output::{AHEAD as AT_ATTEMPT, Attempt};
use super::super::store::tests::{Held, remove, state};
use super::*;
use crate::bind::configfs_pin_tests::{NO_MOUNT, in_a_copy_by};
use crate::bind::fixture::{not_run, quiet_noting, run_body};
use crate::bind::held_directory_tests::{OWNER_ALONE, default_acl};

#[path = "receipt_kept_tests.rs"]
mod kept;

/// Opens the receipt under the owner lock of `state`, as the soak does.
///
/// A child cloned while a case holds an owner lock inherits a descriptor of the lock's open file description. If
/// the case closes its descriptor first, the child's inherited descriptor keeps the lock held, and a nonblocking
/// acquisition returns `WouldBlock` until the child closes it.
fn open(path: &Path, state: &Path) -> Result<File, String> {
    use crate::bind::fixture::{once_free, would_block};
    let lock = once_free(|| Held::acquire(state), would_block)
        .map_err(|error| format!("owner lock: {error}"))?;
    open_receipt(path, &lock)
}

/// Runs `body` as test `id` in a fresh child. After [`ExactChild::spawn`](crate::exact_child::ExactChild::spawn)
/// returns, `in_child` waits up to ten seconds for the child's result. Once the child passes `id`, `in_child`
/// writes each line of the child's standard error that begins with `not run` to its own standard error.
///
/// # Panics
///
/// `in_child` panics if the calling thread's name differs from `id`, the spawn fails, or the child does not pass
/// `id` alone inside the ten seconds.
fn in_child(id: &str, body: impl FnOnce()) {
    use crate::exact_child::{ExactChild, credited, entered, is_child, report};
    assert_eq!(std::thread::current().name(), Some(id), "the case's own ID");
    if is_child(id) {
        report(&entered(id));
        body();
        return;
    }
    let child = ExactChild::spawn(id, &[]).unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    let (outcome, stderr) = child.finish_observed(Instant::now() + Duration::from_secs(10));
    assert!(credited(id, &outcome), "{id} in a fresh child: {outcome:?}");
    for line in stderr.iter().filter(|line| line.starts_with("not run")) {
        let _written = writeln!(std::io::stderr(), "{line}");
    }
}

/// The entries of `state` beside the owner lock's file.
fn records(state: &Path) -> usize {
    let lock = std::ffi::OsStr::new("bind.lock");
    let entries = fs::read_dir(state).unwrap();
    entries
        .filter(|entry| entry.as_ref().unwrap().file_name() != lock)
        .count()
}

fn looped() -> String {
    let error = std::io::Error::from_raw_os_error(libc::ELOOP);
    format!("soak-store/looped: {error}")
}

fn cannot(receipt: &Path, code: i32) -> String {
    let cause = std::io::Error::from_raw_os_error(code);
    format!("{} cannot be created: {cause}", receipt.display())
}

/// `staging` returns the result of `call` with the number of `Entry::stage` calls it made on this thread.
fn staging<T>(call: impl FnOnce() -> T) -> (T, usize) {
    let before = STAGE_CALLS.get();
    let result = call();
    (result, STAGE_CALLS.get() - before)
}

type Seen = std::rc::Rc<std::cell::Cell<Option<usize>>>;

/// The hook snapshots the entry count in `directory` so tests can inspect it after `open` returns.
fn counting(directory: &Path) -> (Seen, impl FnOnce() + 'static) {
    let seen = Seen::default();
    let (into, at) = (seen.clone(), directory.to_owned());
    (seen, move || into.set(Some(records(&at))))
}

#[test]
fn a_refused_staged_receipt_has_no_name_while_it_is_staged_and_leaves_no_entry() {
    let state = state("receipt-staged-refusal");
    looped_store_entry(&state);
    fs::write(state.join("authority"), b"the authority record").unwrap();
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let (seen, count) = counting(&outside);
    BEHIND_OPEN.set(Some(Box::new(count)));

    let (refused, stages) = staging(|| open(&outside.join("authority"), &state).unwrap_err());

    let hook = BEHIND_OPEN.take();
    let kept = fs::read(state.join("authority")).unwrap();
    let left = lookup(&outside.join("authority"));
    let rest = fs::read_dir(&outside).unwrap().count();
    let entries = records(&state);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        (stages, hook.is_none(), seen.get()),
        (1, true, Some(0)),
        "(the files the open staged, the hook ran while the open validated, the directory's entries while the \
         staged file was open): {refused}"
    );
    assert!(
        refused.starts_with("receipt: ") && refused.ends_with(&looped()),
        "the refusal is the check's alone: {refused}"
    );
    assert_eq!(
        kept, b"the authority record",
        "the state directory's record survives the refused open"
    );
    assert_eq!(
        left,
        Some(std::io::ErrorKind::NotFound),
        "the receipt's name holds no file"
    );
    assert_eq!(rest, 0, "the directory the open held holds no entry");
    assert_eq!(
        entries, 2,
        "the state directory holds its record and its store alone"
    );
}

#[test]
fn a_file_another_writer_renames_onto_the_receipt_s_name_ahead_of_a_check_s_refusal_keeps_the_name_and_its_bytes()
 {
    let state = state("receipt-replaced-ahead");
    looped_store_entry(&state);
    let (receipt, written) = (state.join("fresh"), state.join("written"));
    let replaced = receipt.clone();
    let (seen, count) = counting(&state);
    BEHIND_OPEN.set(Some(Box::new(move || {
        count();
        fs::write(&written, b"another writer's file").unwrap();
        fs::rename(&written, &replaced).unwrap();
    })));

    let (refused, stages) = staging(|| open(&receipt, &state).unwrap_err());

    let hook = BEHIND_OPEN.take();
    let kept = read(&receipt);
    let entries = records(&state);
    remove(&state);
    assert_eq!(
        (stages, hook.is_none(), seen.get()),
        (1, true, Some(1)),
        "(the files the open staged, the hook ran while the open validated, the state directory's entries \
         while the staged file was open, the store alone): {refused}"
    );
    assert!(
        refused.starts_with("receipt: ") && refused.ends_with(&looped()),
        "the refusal is the check's alone: {refused}"
    );
    assert_eq!(kept, Ok(b"another writer's file".to_vec()));
    assert_eq!(entries, 2, "the store directory and the writer's file stay");
}

#[test]
fn a_file_another_writer_makes_at_the_receipt_s_name_while_the_open_validates_keeps_its_bytes() {
    let state = state("receipt-writer-s-file");
    let receipt = state.join("fresh");
    let at = receipt.clone();
    let (seen, count) = counting(&state);
    BEHIND_OPEN.set(Some(Box::new(move || {
        count();
        fs::write(&at, b"another writer's file").unwrap();
    })));

    let (refused, stages) = staging(|| open(&receipt, &state).err());

    let hook = BEHIND_OPEN.take();
    let left = (read(&receipt), records(&state));
    remove(&state);
    assert!(
        hook.is_none(),
        "premise: the writer's file appeared while the open validated"
    );
    assert_eq!(
        (stages, seen.get()),
        (1, Some(0)),
        "(the files the open staged, the state directory's entries while the staged file was open)"
    );
    assert_eq!(
        refused,
        Some(cannot(&receipt, libc::EEXIST)),
        "the publish replaces no entry"
    );
    assert_eq!(
        left,
        (Ok(b"another writer's file".to_vec()), 1),
        "the writer's file keeps its bytes and stands alone"
    );
}

#[test]
fn another_writer_s_entry_of_each_kind_made_at_the_receipt_s_name_while_the_open_validates_keeps_the_name()
 {
    use std::os::unix::fs::FileTypeExt;
    type Plant = (&'static str, fn(&Path), fn(&fs::FileType) -> bool);
    let plants: [Plant; 5] = [
        (
            "a file",
            |at| fs::write(at, b"a file").unwrap(),
            fs::FileType::is_file,
        ),
        ("a FIFO", make_fifo, FileTypeExt::is_fifo),
        ("a socket", make_socket, FileTypeExt::is_socket),
        (
            "a symbolic link to an absent name",
            |at| std::os::unix::fs::symlink("absent", at).unwrap(),
            fs::FileType::is_symlink,
        ),
        (
            "a directory",
            |at| fs::create_dir(at).unwrap(),
            fs::FileType::is_dir,
        ),
    ];
    let expected = plants.map(|(kind, ..)| {
        let target = (kind == "a symbolic link to an absent name").then(|| "absent".into());
        (kind, true, (1, Some(0)), true, true, target, 1)
    });
    let mut seen = Vec::new();
    for (kind, plant, is) in plants {
        let state = state("receipt-kinds");
        let receipt = state.join("fresh");
        let at = receipt.clone();
        let (staged, count) = counting(&state);
        BEHIND_OPEN.set(Some(Box::new(move || {
            count();
            plant(&at);
        })));
        let (refused, stages) = staging(|| open(&receipt, &state).err());
        let hook = BEHIND_OPEN.take();
        let stands = fs::symlink_metadata(&receipt).map(|named| named.file_type());
        let target: Option<std::path::PathBuf> = fs::read_link(&receipt).ok();
        let entries = records(&state);
        fs::remove_dir_all(&state).unwrap();
        let unpublished = refused == Some(cannot(&receipt, libc::EEXIST));
        let is_kind = stands.is_ok_and(|named| is(&named));
        let unnamed = (stages, staged.get());
        seen.push((
            kind,
            hook.is_none(),
            unnamed,
            unpublished,
            is_kind,
            target,
            entries,
        ));
    }
    assert_eq!(
        seen, expected,
        "(the kind, its plant ran while the open validated, (the files the open staged, the state directory's \
         entries while the staged file was open), the open refused its create, the entry stands, the target the \
         name reads as a link, the entries of the state directory)"
    );
}

#[test]
fn a_receipt_whose_name_is_at_the_directory_s_limit_is_published_or_refused_with_no_file_left() {
    let mut seen = Vec::new();
    for refused in [false, true] {
        let state = state("receipt-long-name");
        if refused {
            looped_store_entry(&state);
        }
        let directory = fs::File::open(&state).unwrap();
        // SAFETY: `directory` keeps its file descriptor open throughout the call.
        let limit = unsafe { libc::fpathconf(directory.as_raw_fd(), libc::_PC_NAME_MAX) };
        drop(directory);
        let longest = usize::try_from(limit).unwrap() - super::super::partial::PARTIAL_SUFFIX.len();
        let receipt = state.join("r".repeat(longest));
        let (staged, count) = counting(&state);
        BEHIND_OPEN.set(Some(Box::new(count)));
        let (opened, stages) = staging(|| open(&receipt, &state).map(drop));
        let unnamed = (BEHIND_OPEN.take().is_none(), stages, staged.get());
        let left = (read(&receipt), records(&state));
        fs::remove_dir_all(&state).unwrap();
        let check_alone = opened
            .as_ref()
            .is_err_and(|text| text.starts_with("receipt: ") && text.ends_with(&looped()));
        seen.push((refused, opened.is_ok(), check_alone, unnamed, left));
    }
    let gone = std::io::ErrorKind::NotFound;
    assert_eq!(
        seen,
        [
            (false, true, false, (true, 1, Some(0)), (Ok(Vec::new()), 1)),
            (true, false, true, (true, 1, Some(1)), (Err(gone), 1)),
        ],
        "(the store refuses, the receipt opened, the refusal is the check's alone, (the hook ran while the open \
         validated, the files the open staged, the state directory's entries while the staged file was open), \
         the receipt and the entries of the state directory)"
    );
}

#[test]
fn a_created_receipt_stands_at_its_name_as_the_file_the_open_returns_and_leaves_no_other_entry() {
    use std::os::unix::fs::MetadataExt;
    let state = state("receipt-published");
    let (receipt, control) = (state.join("fresh"), state.join("control"));
    drop(fs::File::create(&control).unwrap());
    let (staged, count) = counting(&state);
    BEHIND_OPEN.set(Some(Box::new(count)));
    let (file, stages) = staging(|| open(&receipt, &state).unwrap());
    let hook = BEHIND_OPEN.take();
    let [own, named, plain] = [
        file.metadata().unwrap(),
        fs::symlink_metadata(&receipt).unwrap(),
        fs::symlink_metadata(&control).unwrap(),
    ];
    let entries = records(&state);
    remove(&state);
    assert_eq!(
        (hook.is_none(), stages, staged.get()),
        (true, 1, Some(1)),
        "(the hook ran while the open validated, the files the open staged, the state directory's entries while \
         the staged file was open, the control file alone)"
    );
    assert_eq!(
        (named.dev(), named.ino()),
        (own.dev(), own.ino()),
        "the receipt's name links the file the open returned"
    );
    assert_eq!(
        (named.mode(), named.len()),
        (plain.mode(), 0),
        "an empty regular file with the mode a create of this process gives"
    );
    assert_eq!(entries, 2, "the receipt and the control file stand alone");
}

/// The case's thread takes file system attributes of its own, so its umask of `0o027` differs from the thread
/// group leader's `0o022`. The hook changes the thread's umask to `0` after the read, so the receipt's mode tests
/// whether `open` used the saved mask.
#[test]
fn a_new_receipt_has_the_mode_of_a_create_under_the_calling_thread_s_umask_read_ahead_of_its_create()
 {
    use std::os::unix::fs::MetadataExt;
    let id = "soak::receipt::tests::a_new_receipt_has_the_mode_of_a_create_under_the_calling_thread_s_umask_read_ahead_of_its_create";
    in_child(id, || {
        crate::exact_child::child_only();
        // SAFETY: `umask` swaps the file mode creation mask of this one-case child alone.
        let _earlier = unsafe { libc::umask(0o022) };
        // SAFETY: `unshare` takes its flags by value. With `CLONE_FS` the calling thread gets a copy of the
        // process's file system attributes, so the next `umask` call swaps this thread's mask alone.
        let own = unsafe { (libc::unshare(libc::CLONE_FS), libc::umask(0o027)) };
        let masks = ["/proc/self/status", "/proc/thread-self/status"]
            .map(|source| umask_at(Path::new(source)).map_err(|error| error.kind()));
        assert_eq!(
            (own, masks),
            ((0, 0o022), [Ok(0o022), Ok(0o027)]),
            "premise: ((the result of `unshare`, the umask the thread replaced), the umask of [the thread \
             group's leader, the calling thread])"
        );
        let state = state("receipt-umask");
        let [receipt, control, unmasked] =
            ["fresh", "control", "unmasked"].map(|name| state.join(name));
        let create = |path: &Path| {
            let created = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o666)
                .open(path);
            drop(created.unwrap());
        };
        create(&control);
        let cleared = std::rc::Rc::new(std::cell::Cell::new(None));
        let into = cleared.clone();
        BEHIND_UMASK.set(Some(Box::new(move || {
            // SAFETY: `umask` swaps the file mode creation mask of this one-case child alone.
            into.set(Some(unsafe { libc::umask(0) }));
        })));
        let opened = open(&receipt, &state).map(drop);
        drop(BEHIND_UMASK.take());
        create(&unmasked);
        let modes = [&receipt, &control, &unmasked].map(|path| {
            fs::symlink_metadata(path)
                .map(|named| format!("{:04o}", named.mode() & 0o7777))
                .map_err(|error| error.kind())
        });
        remove(&state);
        let octal = |mode: &str| Ok(mode.to_owned());
        assert_eq!(
            (cleared.get(), &modes[2]),
            (Some(0o027), &octal("0666")),
            "premise: (the umask the hook replaced with 0 behind the umask's read, the mode of a file created \
             with 0666 behind the hook)"
        );
        assert_eq!(opened, Ok(()));
        assert_eq!(
            modes[..2],
            [octal("0640"), octal("0640")],
            "the mode of (the published receipt, a file created with `O_CREAT | O_EXCL` and 0666) under a umask \
             of 027"
        );
    });
}

#[test]
fn a_directory_that_makes_no_unnamed_file_refuses_with_the_requirement_and_the_two_acts() {
    let path = Path::new("/receipts/fresh");
    for code in [libc::EOPNOTSUPP, libc::EISDIR] {
        let error = io::Error::from_raw_os_error(code);
        assert_eq!(
            unstaged(path, &error),
            format!(
                "receipt: /receipts/fresh: a receipt that does not exist yet needs a directory whose file \
                 system makes a file with no name (O_TMPFILE): {error}; create the file first, which the run \
                 then opens, or name a directory of another file system"
            ),
            "the refusal behind `openat` error {code}"
        );
    }
    assert_eq!(
        unstaged(path, &io::Error::from_raw_os_error(libc::ENOSPC)),
        cannot(path, libc::ENOSPC),
        "the refusal behind another `openat` error"
    );
}

#[test]
fn a_new_receipt_is_refused_where_its_directory_s_default_acl_cannot_be_read_and_no_file_is_made() {
    let state = state("receipt-unread-acl");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let (fresh, standing) = (outside.join("fresh"), outside.join("standing"));
    fs::write(&standing, b"an earlier receipt").unwrap();
    let unread = io::Error::from_raw_os_error(libc::EIO);
    UNREAD_ACL.set(Some(libc::EIO));
    let (refused, stages) = staging(|| open(&fresh, &state).err());
    let spent = UNREAD_ACL.take();
    let left = (lookup(&fresh), fs::read_dir(&outside).unwrap().count());
    UNREAD_ACL.set(Some(libc::EIO));
    let existing = open(&standing, &state).map(drop);
    let unspent = UNREAD_ACL.take();
    let kept = read(&standing);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        (refused, stages, spent, left),
        (
            Some(format!(
                "receipt: {}: the default ACL of the receipt's directory: {unread}",
                fresh.display()
            )),
            0,
            None,
            (Some(std::io::ErrorKind::NotFound), 1)
        ),
        "a receipt that does not exist yet: (the refusal, the files the open staged, the scripted error left \
         unspent, (the lookup of the receipt's name, the entries of its directory))"
    );
    assert_eq!(
        (existing, unspent, kept),
        (Ok(()), Some(libc::EIO), Ok(b"an earlier receipt".to_vec())),
        "an existing receipt: (the open, the scripted error left unspent, the receipt's bytes behind the open)"
    );
}

/// `GROUP_WRITES` is `user::rw-,group::rw-,other::r--` in the layout of [`OWNER_ALONE`].
const GROUP_WRITES: [u8; 28] = [
    2, 0, 0, 0, 1, 0, 6, 0, 255, 255, 255, 255, 4, 0, 6, 0, 255, 255, 255, 255, 32, 0, 4, 0, 255,
    255, 255, 255,
];

/// `named_group` is `user::rw-,group::---,group:<group>:r--,mask::r--,other::---` in the layout of
/// [`OWNER_ALONE`]. The named group's entry holds the group's ID in place of the undefined ID.
fn named_group(group: u32) -> Vec<u8> {
    let [low, second, third, high] = group.to_le_bytes();
    vec![
        2, 0, 0, 0, 1, 0, 6, 0, 255, 255, 255, 255, 4, 0, 0, 0, 255, 255, 255, 255, 8, 0, 4, 0,
        low, second, third, high, 16, 0, 4, 0, 255, 255, 255, 255, 32, 0, 0, 0, 255, 255, 255, 255,
    ]
}

/// With a directory default ACL, the file system derives a new file's permissions from the requested mode and
/// the ACL, in the umask's place. Receipt creation requests `0o666` there, so the receipt's mode equals the
/// control's.
#[test]
fn a_new_receipt_in_a_directory_with_a_default_acl_has_the_mode_of_a_plain_create_there() {
    use std::os::unix::fs::MetadataExt;
    let id = "soak::receipt::tests::a_new_receipt_in_a_directory_with_a_default_acl_has_the_mode_of_a_plain_create_there";
    run_body(id, Duration::from_secs(10), || {
        // SAFETY: `getegid` has no caller-side safety preconditions.
        let named = named_group(unsafe { libc::getegid() });
        let rows: [(&str, &[u8], u32); 3] = [
            ("user::rw-,group::---,other::---", &OWNER_ALONE, 0o022),
            ("user::rw-,group::rw-,other::r--", &GROUP_WRITES, 0o027),
            (
                "user::rw-,group::---,group:<the caller's group>:r--,mask::r--,other::---",
                &named,
                0o077,
            ),
        ];
        let octal = |mode: u32| format!("{mode:04o}");
        let mut seen = Vec::new();
        for (acl, stored, mask) in rows {
            // SAFETY: `umask` swaps the file mode creation mask of this one-case child alone.
            let _earlier = unsafe { libc::umask(mask) };
            let state = state("receipt-default-acl");
            let outside = state.with_extension("receipts");
            fs::create_dir(&outside).unwrap();
            let (receipt, control) = (outside.join("fresh"), outside.join("control"));
            let set = default_acl(&outside, stored).map_err(|error| error.raw_os_error());
            let opened = set.is_ok().then(|| {
                let created = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o666)
                    .open(&control);
                drop(created.unwrap());
                let opened = open(&receipt, &state).map(drop);
                let modes = [&control, &receipt].map(|path| {
                    fs::symlink_metadata(path)
                        .map(|named| octal(named.mode() & 0o7777))
                        .map_err(|error| error.kind())
                });
                (opened, modes)
            });
            fs::remove_dir_all(&outside).unwrap();
            remove(&state);
            seen.push((acl, octal(mask), set, opened));
        }
        if (seen.iter()).any(|(_, _, set, _)| *set == Err(Some(libc::EOPNOTSUPP))) {
            not_run("the scratch file system refuses a default ACL");
            return;
        }
        let took =
            |control: u32, receipt: u32| Some((Ok(()), [Ok(octal(control)), Ok(octal(receipt))]));
        assert_eq!(
            seen,
            [
                (rows[0].0, octal(0o022), Ok(()), took(0o600, 0o600)),
                (rows[1].0, octal(0o027), Ok(()), took(0o664, 0o664)),
                (rows[2].0, octal(0o077), Ok(()), took(0o640, 0o640)),
            ],
            "(the directory's default ACL, the umask, the ACL was set, (the receipt's open, the mode of [a file \
             created there with `O_CREAT | O_EXCL` and 0666, the published receipt]))"
        );
    });
}

#[test]
fn the_umask_is_read_from_one_whole_line_of_a_tab_and_octal_digits_up_to_0777_and_from_no_other_text()
 {
    let invalid = Err(std::io::ErrorKind::InvalidData);
    let rows: [(&[u8], Result<u32, std::io::ErrorKind>); 23] = [
        (b"Name:\tsoak\nUmask:\t0022\nState:\tR\n", Ok(0o022)),
        (b"Umask:\t0000\n", Ok(0)),
        (b"Umask:\t777\n", Ok(0o777)),
        (b"Umask:\t0777\n", Ok(0o777)),
        (b"Name:\t\xff\xfe\nUmask:\t0027\n", Ok(0o027)),
        (b"Umask:\t1000\n", invalid),
        (b"Umask:\t7777\n", invalid),
        (b"Umask:\t0027", invalid),
        (b"Umask:\t00", invalid),
        (b"Name:\tsoak\nUmask:\t0022\nSta", invalid),
        (b"Umask:\t0027\r\n", invalid),
        (b"Umask:\t0027\0\n", invalid),
        (b"Name:\tsoak\nState:\tR\n", invalid),
        (b"Umask:\t0022\nUmask:\t0022\n", invalid),
        (b"Umask:\t\n", invalid),
        (b"Umask: 0022\n", invalid),
        (b"Umask:\t0o22\n", invalid),
        (b"Umask:\t0028\n", invalid),
        (b"Umask:\t+022\n", invalid),
        (b"Umask:\t00022\n", invalid),
        (b"Umask:\t0022 \n", invalid),
        (b" Umask:\t0022\n", invalid),
        (b"", invalid),
    ];
    let shown = |status: &[u8]| status.escape_ascii().to_string();
    let seen = rows.map(|(status, _)| {
        (
            shown(status),
            umask_of(status).map_err(|error| error.kind()),
        )
    });
    let expected = rows.map(|(status, answer)| (shown(status), answer));
    assert_eq!(seen, expected, "(the status text, the umask read from it)");
    let own = umask().map_err(|error| error.kind());
    assert!(
        own.is_ok_and(|mask| mask <= 0o777),
        "this thread's status holds one field of that form: {own:?}"
    );
}

fn looped_store_entry(state: &Path) {
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    std::os::unix::fs::symlink(store.join("looped"), store.join("looped")).unwrap();
}

/// The child deadline catches a hang if receipt creation blocks while opening the FIFO.
#[test]
fn a_fifo_in_place_of_the_umask_s_source_refuses_a_new_receipt_inside_the_deadline() {
    use std::os::unix::fs::MetadataExt;
    let id = "soak::receipt::tests::a_fifo_in_place_of_the_umask_s_source_refuses_a_new_receipt_inside_the_deadline";
    in_child(id, || {
        // SAFETY: `umask` swaps the file mode creation mask of this one-case child alone.
        let _earlier = unsafe { libc::umask(0o022) };
        let state = state("receipt-umask-source");
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let (fifo, text) = (outside.join("fifo"), outside.join("text"));
        make_fifo(&fifo);
        fs::write(&text, "Name:\tsoak\nUmask:\t0077\n").unwrap();
        let mut seen = Vec::new();
        for (row, source) in [("a FIFO", &fifo), ("a regular file", &text)] {
            let receipt = outside.join(format!("fresh-{}", seen.len()));
            UMASK_AT.set(Some(source.clone()));
            let (opened, stages) = staging(|| open(&receipt, &state).map(drop));
            let read = UMASK_AT.take().is_none();
            let mode = fs::symlink_metadata(&receipt)
                .map(|named| format!("{:04o}", named.mode() & 0o7777))
                .map_err(|error| error.kind());
            seen.push((row, read, opened, stages, mode));
        }
        let entries = fs::read_dir(&outside).unwrap().count();
        fs::remove_dir_all(&outside).unwrap();
        remove(&state);
        let refusal = format!("receipt: {UMASK_SOURCE}: not a regular file");
        let gone = Err(std::io::ErrorKind::NotFound);
        assert_eq!(
            seen,
            [
                ("a FIFO", true, Err(refusal), 0, gone),
                ("a regular file", true, Ok(()), 1, Ok("0600".to_owned())),
            ],
            "(what stands in place of the umask's source, the open read it, the receipt's open, the files the \
             open staged, the receipt's mode under a source that states a umask of 077)"
        );
        assert_eq!(entries, 3, "the FIFO, the text and the second receipt");
    });
}

#[test]
fn the_umask_s_read_takes_a_regular_file_within_its_byte_bound_and_retries_a_bounded_run_of_interrupts()
 {
    use crate::bind::INTERRUPTED;
    type Plant = Box<dyn Fn(&Path)>;
    type Answer = Result<u32, (io::ErrorKind, String)>;
    let dir = state("receipt-umask-read");
    let source = dir.join("status");
    let field = b"Umask:\t0027\n";
    let padded = |len: usize| [&field[..], &vec![b'\n'; len - field.len()]].concat();
    let text = |bytes: Vec<u8>| -> Plant { Box::new(move |at| fs::write(at, &bytes).unwrap()) };
    let whole = || text(b"Name:\tsoak\nUmask:\t0027\nState:\tR\n".to_vec());
    let failed = |kind: io::ErrorKind, text: &str| -> Answer { Err((kind, text.to_owned())) };
    let os = |code: i32| -> Answer {
        let error = io::Error::from_raw_os_error(code);
        Err((error.kind(), error.to_string()))
    };
    let irregular = || failed(io::ErrorKind::InvalidInput, "not a regular file");
    let long = format!("holds more than {UMASK_BYTES} bytes");
    let rows: Vec<(&str, Plant, u32, u32, Answer)> = vec![
        ("a status text", whole(), 0, 0, Ok(0o027)),
        (
            "a text at the byte bound",
            text(padded(UMASK_BYTES)),
            0,
            0,
            Ok(0o027),
        ),
        (
            "a text one byte past the byte bound",
            text(padded(UMASK_BYTES + 1)),
            0,
            0,
            failed(io::ErrorKind::InvalidData, &long),
        ),
        ("a FIFO", Box::new(make_fifo), 0, 0, irregular()),
        (
            "a directory",
            Box::new(|at| fs::create_dir(at).unwrap()),
            0,
            0,
            irregular(),
        ),
        ("no entry", Box::new(|_| {}), 0, 0, os(libc::ENOENT)),
        (
            "a status text whose name holds bytes outside UTF-8",
            text(b"Name:\t\xff\xfe\nUmask:\t0027\n".to_vec()),
            0,
            0,
            Ok(0o027),
        ),
        (
            "a text whose open is interrupted once more than its retries",
            whole(),
            OPEN_RETRIES + 1,
            0,
            os(libc::EINTR),
        ),
        (
            "a text whose open is interrupted on each retry but the last",
            whole(),
            OPEN_RETRIES,
            0,
            Ok(0o027),
        ),
        (
            "a text whose first read is interrupted once more than its retries",
            whole(),
            0,
            OPEN_RETRIES + 1,
            os(libc::EINTR),
        ),
        (
            "a text whose first read is interrupted on each retry but the last",
            whole(),
            0,
            OPEN_RETRIES,
            Ok(0o027),
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (row, plant, opens, reads, answer) in rows {
        plant(&source);
        INTERRUPTED.set(opens);
        INTERRUPTED_READS.set(reads);
        let read = umask_at(&source).map_err(|error| (error.kind(), error.to_string()));
        let made = (
            opens - INTERRUPTED.replace(0),
            reads - INTERRUPTED_READS.replace(0),
        );
        match fs::symlink_metadata(&source) {
            Ok(planted) if planted.is_dir() => fs::remove_dir(&source).unwrap(),
            Ok(_) => fs::remove_file(&source).unwrap(),
            Err(_) => {}
        }
        seen.push((row, read, made));
        expected.push((row, answer, (opens, reads)));
    }
    remove(&dir);
    assert_eq!(
        seen, expected,
        "(what stands at the source, the umask read from it, the interrupted (opens, reads) the read made)"
    );
}

fn lookup(path: &Path) -> Option<std::io::ErrorKind> {
    fs::symlink_metadata(path).err().map(|error| error.kind())
}

fn read(path: &Path) -> Result<Vec<u8>, std::io::ErrorKind> {
    fs::read(path).map_err(|error| error.kind())
}

#[test]
fn the_receipt_cases_open_holds_a_spawn_guard_membership_while_it_holds_the_owner_lock() {
    in_child(
        "soak::receipt::tests::the_receipt_cases_open_holds_a_spawn_guard_membership_while_it_holds_the_owner_lock",
        || {
            use crate::bind::fixture::{EDGES, Edge, memberships};
            fn free(state: &Path) -> Result<(), std::io::ErrorKind> {
                let taken = OwnerLock::acquire(state).map(drop);
                taken.map_err(|error| error.kind())
            }
            let state = state("receipt-membership");
            let receipt = state.join("fresh");
            let during = std::rc::Rc::new(std::cell::Cell::new(None));
            let (seen, held) = (std::rc::Rc::clone(&during), state.clone());
            BEHIND_PARENT.set(Some(Box::new(move || {
                seen.set(Some((memberships(), free(&held))));
            })));
            let edges = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let (noted, probed) = (std::rc::Rc::clone(&edges), state.clone());
            EDGES.set(Some(Box::new(move |edge| {
                noted
                    .borrow_mut()
                    .push((edge, memberships(), free(&probed)));
            })));
            let before = memberships();
            let opened = open(&receipt, &state).map(drop);
            let after = memberships();
            drop((BEHIND_PARENT.take(), EDGES.take()));
            remove(&state);
            let would_block = Err(std::io::ErrorKind::WouldBlock);
            assert_eq!(
                (before, during.get(), opened, after),
                (0, Some((1, would_block)), Ok(()), 0)
            );
            assert_eq!(
                edges.take(),
                [(Edge::Start, 0, Ok(())), (Edge::End, 1, Ok(()))],
                "the owner lock is free where its membership starts and where it ends"
            );
        },
    );
}

/// `Writable` attempts to restore directory mode 0o700 before assertions and during panic unwinding.
struct Writable(std::path::PathBuf);

impl Drop for Writable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _restored = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

fn shut(directory: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o500)).unwrap();
}

/// The refusal tests require mode 0o500 to block the caller from unlinking an entry.
fn unlink_binds() -> bool {
    let probe = state("receipt-unlink-probe");
    fs::write(probe.join("entry"), b"").unwrap();
    let writable = Writable(probe.clone());
    shut(&probe);
    let refused = fs::remove_file(probe.join("entry")).is_err();
    drop(writable);
    remove(&probe);
    if !refused {
        let _written = writeln!(
            std::io::stderr(),
            "not run: the caller passes the write check of a directory of mode 0o500"
        );
    }
    refused
}

/// The unread-name row requires mode 0o000 to block the caller's lookup of an entry.
fn lookup_binds() -> bool {
    use std::os::unix::fs::PermissionsExt;
    let probe = state("receipt-lookup-probe");
    fs::write(probe.join("entry"), b"").unwrap();
    let writable = Writable(probe.clone());
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o000)).unwrap();
    let refused = fs::symlink_metadata(probe.join("entry")).is_err();
    drop(writable);
    remove(&probe);
    if !refused {
        let _written = writeln!(
            std::io::stderr(),
            "not run: the caller passes the search check of a directory of mode 0o000"
        );
    }
    refused
}

#[test]
fn a_receipt_whose_guard_cannot_look_up_the_store_directory_is_refused_and_creates_no_file() {
    let state = state("receipt-guard-lookup");
    let looped = state.join(STORE_DIR);
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    let mode = <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode;
    let (lookup_only, owner_all) = (mode(0o500), mode(0o700));
    fs::set_permissions(&outside, lookup_only).unwrap();
    let (refusal, stages) = staging(|| open(&receipt, &state).err());
    let entry = lookup(&receipt);
    fs::set_permissions(&outside, owner_all).unwrap();
    fs::remove_dir_all(&outside).unwrap();
    fs::remove_file(&looped).unwrap();
    remove(&state);
    assert_eq!(refusal, Some(no_store_directory()));
    assert_eq!(stages, 0, "the refusal came ahead of any staged file");
    assert_eq!(
        entry,
        Some(std::io::ErrorKind::NotFound),
        "the refused open created no entry"
    );
}

fn no_store_directory() -> String {
    format!(
        "receipt: the soak-store directory: {}; {}",
        std::io::Error::from(std::io::ErrorKind::NotADirectory),
        crate::soak::store::PRIVATE_STORE
    )
}

/// When `state.join(STORE_DIR)` names a symlink or regular file, `open_receipt` refuses the receipt before creation
/// or truncation.
#[test]
fn a_receipt_beside_a_store_entry_that_is_no_directory_is_refused_and_writes_no_file() {
    type Plant = (&'static str, fn(&Path, &Path));
    let plants: [Plant; 3] = [
        ("a dangling link", |store, outside| {
            std::os::unix::fs::symlink(outside.join("absent"), store).unwrap()
        }),
        ("a regular file", |store, _| {
            fs::write(store, b"a regular file").unwrap()
        }),
        ("a link to a directory", |store, outside| {
            std::os::unix::fs::symlink(outside, store).unwrap()
        }),
    ];
    let mut results = Vec::new();
    for (case, plant) in plants {
        let state = state("receipt-store-entry");
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        plant(&state.join(STORE_DIR), &outside);
        let absent = outside.join("receipt");
        let (created, stages) = staging(|| open(&absent, &state).err());
        let entry = lookup(&absent);
        let existing = outside.join("existing");
        fs::write(&existing, b"an earlier receipt").unwrap();
        let opened = open(&existing, &state).err();
        let kept = fs::read(&existing).unwrap();
        fs::remove_dir_all(&outside).unwrap();
        remove(&state);
        results.push((case, created, stages, entry, opened, kept));
    }
    for (case, created, stages, entry, opened, kept) in results {
        assert_eq!(created, Some(no_store_directory()), "{case}");
        assert_eq!(
            stages, 0,
            "{case}: the refusal came ahead of any staged file"
        );
        assert_eq!(
            entry,
            Some(std::io::ErrorKind::NotFound),
            "{case}: the refused open created no entry"
        );
        assert_eq!(
            opened,
            Some(no_store_directory()),
            "{case}: an existing receipt reads the absent receipt's text"
        );
        assert_eq!(
            kept, b"an earlier receipt",
            "{case}: the refused open leaves the existing receipt's bytes"
        );
    }
}

#[test]
fn an_existing_receipt_beside_a_state_directory_it_cannot_list_is_refused_and_keeps_its_bytes() {
    // Root lists a directory whatever its mode, so only another user reaches the refusal.
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        return;
    }
    let state = state("receipt-state-unlisted");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let existing = outside.join("existing");
    fs::write(&existing, b"an earlier receipt").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let mode = <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode;
    fs::set_permissions(&state, mode(0o300)).unwrap();
    let refusal = open_receipt(&existing, &lock).err();
    let kept = fs::read(&existing).unwrap();
    fs::set_permissions(&state, mode(0o700)).unwrap();
    fs::remove_file(&existing).unwrap();
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    let denied = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        (refusal, kept.as_slice()),
        (
            Some(format!("receipt: the state directory: {denied}")),
            &b"an earlier receipt"[..]
        ),
        "the alias scan names the state directory it cannot list and leaves the receipt's bytes"
    );
}

#[test]
fn an_existing_receipt_beside_a_soak_store_it_cannot_list_is_refused_and_keeps_its_bytes() {
    // Root lists a directory whatever its mode, so only another user reaches the refusal.
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        return;
    }
    let state = state("receipt-store-unlisted");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    let mode = <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode;
    fs::set_permissions(&store, mode(0o300)).unwrap();
    let existing = state.join("receipt");
    fs::write(&existing, b"an earlier receipt").unwrap();
    let refusal = open(&existing, &state).err();
    let kept = fs::read(&existing).unwrap();
    fs::set_permissions(&store, mode(0o700)).unwrap();
    remove(&state);
    let denied = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        (refusal, kept.as_slice()),
        (
            Some(format!(
                "receipt: the soak-store directory: {denied}; {}",
                super::super::store::PRIVATE_STORE
            )),
            &b"an earlier receipt"[..]
        ),
        "the alias scan names the soak store it cannot list and leaves the receipt's bytes"
    );
}

#[test]
fn an_existing_receipt_beside_a_store_spelling_it_cannot_list_is_refused_under_that_spelling() {
    // Root lists a directory whatever its mode, so only another user reaches the refusal.
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        let _written = writeln!(
            std::io::stderr(),
            "not run: root lists a directory of mode 0o300"
        );
        return;
    }
    let state = state("receipt-spelling-unlisted");
    let spelled = state.join("Soak-Store");
    fs::create_dir(&spelled).unwrap();
    let apart = lookup(&state.join(STORE_DIR));
    let mode = <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode;
    fs::set_permissions(&spelled, mode(0o300)).unwrap();
    let existing = state.join("receipt");
    fs::write(&existing, b"an earlier receipt").unwrap();
    let refusal = open(&existing, &state).err();
    let kept = fs::read(&existing).unwrap();
    fs::set_permissions(&spelled, mode(0o700)).unwrap();
    fs::remove_dir(&spelled).unwrap();
    remove(&state);
    assert_eq!(
        apart,
        Some(std::io::ErrorKind::NotFound),
        "premise: the scratch directory tells the spellings apart"
    );
    let denied = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        (refusal, kept.as_slice()),
        (
            Some(format!(
                "receipt: the Soak-Store directory: {denied}; soak-store names no entry here: where this volume was soaked before, {RESTORE}; where this is its first run, move Soak-Store out of the state directory and run again"
            )),
            &b"an earlier receipt"[..]
        ),
        "the alias scan names the spelling it cannot list, gives the act of a spelling that is no store, and leaves the receipt's bytes"
    );
}

#[test]
fn a_receipt_naming_an_absent_soak_store_entry_is_refused_and_creates_no_file() {
    let state = state("receipt-store-absent");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    fs::write(store.join("shard-0"), b"a shard record").unwrap();
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let link = outside.join("store");
    std::os::unix::fs::symlink(&store, &link).unwrap();
    let mut results = Vec::new();
    for (directory, name) in [
        (&store, "shard-1"),
        (&link, "shard-1"),
        (&store, "receipt"),
        (&store, "shard-1.tmp"),
    ] {
        let (refusal, stages) = staging(|| open(&directory.join(name), &state).err());
        let entries = fs::read_dir(&store).unwrap().count();
        results.push((name, refusal, stages, entries));
    }
    let existing = open(&store.join("shard-0"), &state).err();
    let kept = fs::read(store.join("shard-0")).unwrap();
    let beside = open(&outside.join("shard-1.tmp"), &state).err();
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    for (name, refusal, stages, entries) in results {
        assert_eq!(
            refusal,
            Some(format!(
                "KESTRIKE_SOAK_RECEIPT names the soak-store/{name} record"
            )),
            "a receipt at the absent store entry {name} is refused"
        );
        assert_eq!(
            stages, 0,
            "{name}: the refusal came ahead of any staged file"
        );
        assert_eq!(entries, 1, "{name}: the refused open created no entry");
    }
    assert_eq!(
        existing,
        Some("KESTRIKE_SOAK_RECEIPT names the soak-store/shard-0 record".to_owned()),
        "an entry that stands in the store is refused by the alias check"
    );
    assert_eq!(kept, b"a shard record", "the store entry keeps its bytes");
    assert_eq!(
        beside, None,
        "a name of the store that marks no directory as one opens in another directory"
    );
}

/// The swap runs after the receipt's parent opens, so the receipt opens the store's item through the parent while
/// the scan lists the empty directory. `BEHIND_ALIAS` restores the store before `still_store` checks which directory
/// the store path names.
#[test]
fn a_receipt_naming_a_store_item_is_refused_where_an_empty_directory_stood_for_the_store_during_the_scan()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-store-swapped");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    fs::write(store.join("shard-0"), b"a shard record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let aside = state.with_extension("store-aside");
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_PARENT.set(Some(Box::new(move || {
        fs::rename(&at, &moved).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&at).unwrap();
    })));
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_ALIAS.set(Some(Box::new(move || {
        fs::remove_dir(&at).unwrap();
        fs::rename(&moved, &at).unwrap();
    })));
    let refused = open_receipt(&store.join("shard-0"), &lock).err();
    let swapped = BEHIND_PARENT.take().is_none();
    let restored = BEHIND_ALIAS.take().is_none();
    let kept = fs::read(store.join("shard-0")).unwrap();
    drop(lock);
    remove(&state);
    assert!(
        swapped && restored,
        "premise: the empty directory stood at the store's name from the parent's open to the scan's end"
    );
    assert_eq!(
        refused,
        Some(store_moved()),
        "the store's name named the scanned stand-in at the scan and the store at the last check"
    );
    assert_eq!(kept, b"a shard record", "the store entry keeps its bytes");
}

fn store_moved() -> String {
    format!("receipt: the {STORE_DIR} name resolves otherwise than at the alias scan")
}

/// `BEHIND_OPEN` moves the opened record out of its directory ahead of the alias scan, so the scan lists no entry
/// of its inode, and `BEHIND_ALIAS` puts it back ahead of the last checks. `open_receipt` rejects the restored
/// receipt by its opened parent directory and entry name.
#[test]
fn an_existing_record_moved_aside_during_the_alias_scan_and_put_back_is_refused_and_keeps_its_bytes()
 {
    let state = state("receipt-record-aside");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    fs::write(store.join("shard-0"), b"a shard record").unwrap();
    fs::write(state.join(MAPPINGS_NAME), b"the mappings record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let aside = state.with_extension("record-aside");
    let mut results = Vec::new();
    for (receipt, record) in [
        (store.join("shard-0"), format!("{STORE_DIR}/shard-0")),
        (state.join(MAPPINGS_NAME), MAPPINGS_NAME.to_owned()),
    ] {
        let before = fs::read(&receipt).unwrap();
        let (at, moved) = (receipt.clone(), aside.clone());
        BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
        let (at, moved) = (receipt.clone(), aside.clone());
        BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
        let refused = open_receipt(&receipt, &lock).err();
        let moved = BEHIND_OPEN.take().is_none() && BEHIND_ALIAS.take().is_none();
        let kept = fs::read(&receipt).unwrap() == before;
        results.push((record, refused, moved, kept));
    }
    drop(lock);
    remove(&state);
    for (record, refused, moved, kept) in results {
        assert!(
            moved,
            "{record}: premise: the record stood aside through the scan and back for the last checks"
        );
        assert_eq!(
            refused,
            Some(format!("KESTRIKE_SOAK_RECEIPT names the {record} record")),
            "{record}: the opened parent and the name refuse the receipt the scan missed"
        );
        assert!(kept, "{record}: the record keeps its bytes");
    }
}

/// `BEHIND_OPEN` moves the shard record out of the store ahead of the alias scan and `BEHIND_ALIAS` puts it back,
/// so the alias scan runs while the record stands outside the store. `BEHIND_STILL_STORE` renames the store
/// directory after `still_store` compares the store's name with the scanned directory. The receipt's path runs
/// through a descriptor of the store and reaches the record after the rename. The parent-and-name rule matches the
/// opened parent against the directory the scan listed.
#[test]
fn a_store_record_is_refused_where_the_store_leaves_its_name_behind_the_last_store_check() {
    let state = state("receipt-store-leaves");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    let record = store.join("shard-0");
    fs::write(&record, b"a shard record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&store).unwrap();
    let receipt = held.anchored().join("shard-0");
    let aside = state.with_extension("record-aside");
    let away = state.with_extension("store-away");
    let (at, moved) = (record.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let (at, moved) = (record.clone(), aside.clone());
    BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
    let (at, moved) = (store.clone(), away.clone());
    BEHIND_STILL_STORE.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = [
        BEHIND_OPEN.take().is_none(),
        BEHIND_ALIAS.take().is_none(),
        BEHIND_STILL_STORE.take().is_none(),
    ];
    if ran[2] {
        fs::rename(&away, &store).unwrap();
    }
    let kept = fs::read(&record).ok();
    drop(held);
    drop(lock);
    remove(&state);
    assert_eq!(
        ran, [true; 3],
        "premise: the record stood aside through the scan, and the store left its name behind still_store"
    );
    assert_eq!(
        refused,
        Some(format!(
            "KESTRIKE_SOAK_RECEIPT names the {STORE_DIR}/shard-0 record"
        )),
        "the scanned store directory refuses a receipt opened in it"
    );
    assert_eq!(
        kept.as_deref(),
        Some(&b"a shard record"[..]),
        "the store record keeps its bytes"
    );
}

#[test]
fn an_outside_symbolic_link_to_a_store_record_is_refused_where_the_store_leaves_its_name_behind_the_last_store_check()
 {
    let state = state("receipt-symlink-store-leaves");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    let record = store.join("shard-0");
    fs::write(&record, b"a shard record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&store).unwrap();
    let receipt = state.with_extension("receipt-link");
    std::os::unix::fs::symlink(held.anchored().join("shard-0"), &receipt).unwrap();
    let aside = state.with_extension("record-aside");
    let away = state.with_extension("store-away");
    let (at, moved) = (record.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let (at, moved) = (record.clone(), aside.clone());
    BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
    let (at, moved) = (store.clone(), away.clone());
    BEHIND_STILL_STORE.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = [
        BEHIND_OPEN.take().is_none(),
        BEHIND_ALIAS.take().is_none(),
        BEHIND_STILL_STORE.take().is_none(),
    ];
    if ran[2] {
        fs::rename(&away, &store).unwrap();
    }
    let kept = fs::read(&record).ok();
    fs::remove_file(&receipt).unwrap();
    drop(held);
    drop(lock);
    remove(&state);
    assert_eq!(
        ran, [true; 3],
        "premise: the record stood aside through the scan, and the store left its name behind still_store"
    );
    assert_eq!(
        refused,
        Some(format!(
            "KESTRIKE_SOAK_RECEIPT names the {STORE_DIR}/shard-0 record"
        )),
        "the scanned store directory refuses the entry the receipt's link resolves to"
    );
    assert_eq!(
        kept.as_deref(),
        Some(&b"a shard record"[..]),
        "the store record keeps its bytes"
    );
}

/// The reader lets `open_receipt` open the FIFO for writing.
#[test]
fn a_fifo_in_the_store_is_refused_by_its_opened_parent_where_the_store_leaves_its_name_behind_the_last_store_check()
 {
    let state = state("receipt-store-leaves-fifo");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    let fifo = store.join("fifo");
    make_fifo(&fifo);
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&store).unwrap();
    let receipt = held.anchored().join("fifo");
    let aside = state.with_extension("fifo-aside");
    let away = state.with_extension("store-away");
    let (at, moved) = (fifo.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let (at, moved) = (fifo.clone(), aside.clone());
    BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
    let (at, moved) = (store.clone(), away.clone());
    BEHIND_STILL_STORE.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = [
        BEHIND_OPEN.take().is_none(),
        BEHIND_ALIAS.take().is_none(),
        BEHIND_STILL_STORE.take().is_none(),
    ];
    if ran[2] {
        fs::rename(&away, &store).unwrap();
    }
    drop(reader);
    drop(held);
    drop(lock);
    remove(&state);
    assert_eq!(
        ran, [true; 3],
        "premise: the FIFO stood aside through the scan, and the store left its name behind still_store"
    );
    assert_eq!(
        refused,
        Some(format!(
            "KESTRIKE_SOAK_RECEIPT names the {STORE_DIR}/fifo record"
        )),
        "the opened parent's match against the scanned store refuses the FIFO"
    );
}

/// `BEHIND_STATE_LISTING` renames the store directory after the state listing returns the store's name, so the
/// alias scan's lookup of that name finds no entry. The receipt's path runs through a descriptor of the store and
/// reaches the shard record after the rename.
#[test]
fn a_store_record_is_refused_where_the_store_leaves_its_name_between_the_state_listing_and_its_lookup()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-store-leaves-listing");
    let store = state.join(STORE_DIR);
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    let record = store.join("shard-0");
    fs::write(&record, b"a shard record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&store).unwrap();
    let receipt = held.anchored().join("shard-0");
    let away = state.with_extension("store-away");
    let (at, moved) = (store.clone(), away.clone());
    BEHIND_STATE_LISTING.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = BEHIND_STATE_LISTING.take().is_none();
    if ran {
        fs::rename(&away, &store).unwrap();
    }
    let kept = fs::read(&record).ok();
    drop(held);
    drop(lock);
    remove(&state);
    assert!(
        ran,
        "premise: the store stood at its name through the state listing and left it behind the listing"
    );
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        refused,
        Some(format!("receipt: the {STORE_DIR} directory: {missing}")),
        "a listed store name whose lookup finds no entry refuses the receipt"
    );
    assert_eq!(
        kept.as_deref(),
        Some(&b"a shard record"[..]),
        "the store record keeps its bytes"
    );
}

/// A case-folding directory resolves ASCII case variants of [`STORE_DIR`] to the same entry, so a state listing
/// there can return the store as `Soak-Store`. `BEHIND_STATE_LISTING` renames the entry at that spelling after the
/// listing returns it, so the lookups of [`STORE_DIR`] and of the spelling find no entry. The receipt's path runs
/// through a descriptor of the renamed directory and reaches its file after the rename.
#[test]
fn a_receipt_is_refused_where_a_store_spelling_in_another_case_leaves_its_name_between_the_state_listing_and_its_lookup()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-store-case-leaves-listing");
    let spelled = state.join("Soak-Store");
    fs::DirBuilder::new().mode(0o700).create(&spelled).unwrap();
    let record = spelled.join("shard-0");
    fs::write(&record, b"a shard record").unwrap();
    let apart = fs::symlink_metadata(state.join(STORE_DIR))
        .err()
        .map(|error| error.kind());
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&spelled).unwrap();
    let receipt = held.anchored().join("shard-0");
    let away = state.with_extension("store-away");
    let (at, moved) = (spelled.clone(), away.clone());
    BEHIND_STATE_LISTING.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = BEHIND_STATE_LISTING.take().is_none();
    if ran {
        fs::rename(&away, &spelled).unwrap();
    }
    let kept = fs::read(&record).ok();
    drop(held);
    drop(lock);
    fs::remove_file(&record).unwrap();
    fs::remove_dir(&spelled).unwrap();
    remove(&state);
    assert_eq!(
        apart,
        Some(std::io::ErrorKind::NotFound),
        "premise: the scratch directory tells the spellings apart"
    );
    assert!(
        ran,
        "premise: the spelling stood through the state listing and left its name behind the listing"
    );
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        refused,
        Some(format!("receipt: the Soak-Store directory: {missing}")),
        "a listed spelling of the store's name whose lookup finds no entry refuses the receipt under that spelling"
    );
    assert_eq!(
        kept.as_deref(),
        Some(&b"a shard record"[..]),
        "the file behind the spelling keeps its bytes"
    );
}

/// `BEHIND_STATE_LISTING` moves the directory aside after the listing records `spelling`,
/// `BEHIND_STORE_LOOKUP` puts it back after the lookup of [`STORE_DIR`] finds no entry, and `BEHIND_ALIAS` moves it
/// aside again ahead of `still_store`'s lookup. The receipt reaches the directory's file through a descriptor.
#[test]
fn a_receipt_is_refused_where_a_listed_store_spelling_leaves_comes_back_behind_the_store_s_lookup_and_leaves_again()
 {
    use std::os::unix::fs::DirBuilderExt;
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    let mut results = Vec::new();
    for (spelling, expected) in [
        (
            STORE_DIR,
            format!("receipt: the {STORE_DIR} directory: {missing}"),
        ),
        (
            "Soak-Store",
            "KESTRIKE_SOAK_RECEIPT names the Soak-Store/shard-0 record".to_owned(),
        ),
    ] {
        let state = state("receipt-store-back-behind-lookup");
        let spelled = state.join(spelling);
        fs::DirBuilder::new().mode(0o700).create(&spelled).unwrap();
        let record = spelled.join("shard-0");
        fs::write(&record, b"a shard record").unwrap();
        let apart = spelling == STORE_DIR || lookup(&state.join(STORE_DIR)).is_some();
        let lock = OwnerLock::acquire(&state).unwrap();
        let held = HeldDirectory::open(&spelled).unwrap();
        let receipt = held.anchored().join("shard-0");
        let away = state.with_extension("store-away");
        let (at, moved) = (spelled.clone(), away.clone());
        BEHIND_STATE_LISTING.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
        let (at, moved) = (spelled.clone(), away.clone());
        BEHIND_STORE_LOOKUP.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
        let (at, moved) = (spelled.clone(), away.clone());
        BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
        let refused = open_receipt(&receipt, &lock).err();
        let ran = [
            BEHIND_STATE_LISTING.take().is_none(),
            BEHIND_STORE_LOOKUP.take().is_none(),
        ];
        drop(BEHIND_ALIAS.take());
        if lookup(&away).is_none() {
            fs::rename(&away, &spelled).unwrap();
        }
        let kept = fs::read(&record).ok();
        drop(held);
        drop(lock);
        fs::remove_file(&record).unwrap();
        fs::remove_dir(&spelled).unwrap();
        remove(&state);
        results.push((spelling, apart, ran, refused, expected, kept));
    }
    for (spelling, apart, ran, refused, expected, kept) in results {
        assert!(
            apart,
            "{spelling}: premise: the scratch directory tells the spellings apart"
        );
        assert_eq!(
            ran, [true; 2],
            "{spelling}: premise: the directory left its name behind the state listing and came back behind the \
             lookup of the store's name"
        );
        assert_eq!(
            refused,
            Some(expected),
            "{spelling}: the directory the listing returned is refused or read as the store"
        );
        assert_eq!(
            kept.as_deref(),
            Some(&b"a shard record"[..]),
            "{spelling}: the file behind the spelling keeps its bytes"
        );
    }
}

/// Where [`STORE_DIR`] names no entry, the alias scan treats a directory at another spelling as the store, as a
/// case-folding directory would resolve it. `open_receipt` accepts an outside receipt and rejects one naming
/// `shard-0` inside the directory. If the other spelling names a non-directory entry, `open_receipt` rejects the
/// outside receipt.
#[test]
fn another_spelling_of_the_store_s_name_admits_an_outside_receipt_where_it_names_a_directory_and_refuses_it_where_it_names_none()
 {
    type Plant = (&'static str, fn(&Path, &Path));
    let plants: [Plant; 4] = [
        ("a directory", |spelled, _| {
            fs::create_dir(spelled).unwrap();
            fs::write(spelled.join("shard-0"), b"a shard record").unwrap();
        }),
        ("a regular file", |spelled, _| {
            fs::write(spelled, b"a regular file").unwrap()
        }),
        ("a FIFO", |spelled, _| make_fifo(spelled)),
        ("a link to a directory", |spelled, outside| {
            std::os::unix::fs::symlink(outside, spelled).unwrap()
        }),
    ];
    let mut results = Vec::new();
    for (case, plant) in plants {
        let state = state("receipt-store-spelling-kind");
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let spelled = state.join("Soak-Store");
        plant(&spelled, &outside);
        let apart = lookup(&state.join(STORE_DIR));
        let existing = outside.join("existing");
        fs::write(&existing, b"an earlier receipt").unwrap();
        let lock = OwnerLock::acquire(&state).unwrap();
        let opened = open_receipt(&existing, &lock).map(drop);
        let left = fs::read(&existing).unwrap();
        let directory = fs::symlink_metadata(&spelled).unwrap().is_dir();
        let inside = directory.then(|| {
            let record = spelled.join("shard-0");
            let refused = open_receipt(&record, &lock).err();
            let kept = fs::read(&record).unwrap();
            fs::remove_file(&record).unwrap();
            fs::remove_dir(&spelled).unwrap();
            (refused, kept)
        });
        drop(lock);
        fs::remove_dir_all(&outside).unwrap();
        remove(&state);
        results.push((case, apart, opened, left, inside));
    }
    for (case, apart, opened, left, inside) in results {
        assert_eq!(
            apart,
            Some(std::io::ErrorKind::NotFound),
            "{case}: premise: the scratch directory tells the spellings apart"
        );
        let Some((refused, kept)) = inside else {
            assert_eq!(
                opened,
                Err(format!(
                    "receipt: the Soak-Store directory: {}; soak-store names no entry here: where this volume was soaked before, {RESTORE}; where this is its first run, move Soak-Store out of the state directory and run again",
                    std::io::ErrorKind::NotADirectory
                )),
                "{case}: an entry at the spelling that is no directory refuses the receipt under that spelling"
            );
            assert_eq!(
                left, b"an earlier receipt",
                "{case}: the refused receipt keeps its bytes"
            );
            continue;
        };
        assert_eq!(
            opened,
            Ok(()),
            "{case}: a receipt outside the directory opens"
        );
        assert_eq!(
            left, b"an earlier receipt",
            "{case}: and keeps its bytes behind the open"
        );
        assert_eq!(
            refused.as_deref(),
            Some("KESTRIKE_SOAK_RECEIPT names the Soak-Store/shard-0 record"),
            "{case}: the directory's file is refused as a store record"
        );
        assert_eq!(
            kept, b"a shard record",
            "{case}: the directory's file keeps its bytes"
        );
    }
}

#[test]
fn a_receipt_link_pointed_at_another_outside_file_behind_the_last_store_check_is_refused_and_both_files_keep_their_bytes()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-link-repointed");
    let outside = state.with_extension("receipts");
    fs::DirBuilder::new().mode(0o700).create(&outside).unwrap();
    let (first, second) = (outside.join("first"), outside.join("second"));
    fs::write(&first, b"the first file").unwrap();
    fs::write(&second, b"the second file").unwrap();
    let receipt = outside.join("receipt");
    std::os::unix::fs::symlink(&first, &receipt).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let (link, target) = (receipt.clone(), second.clone());
    BEHIND_STILL_STORE.set(Some(Box::new(move || {
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
    })));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = BEHIND_STILL_STORE.take().is_none();
    let kept = [&first, &second].map(|path| fs::read(path).ok());
    drop(lock);
    for entry in [&receipt, &first, &second] {
        fs::remove_file(entry).unwrap();
    }
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    assert!(
        ran,
        "premise: the link pointed at the second file behind the last store check"
    );
    assert_eq!(
        refused.as_deref(),
        Some("receipt: the receipt's path names another entry than the one opened"),
        "the resolved path's entry is another file than the opened one"
    );
    assert_eq!(
        kept,
        [
            Some(b"the first file".to_vec()),
            Some(b"the second file".to_vec())
        ],
        "the opened file and the link's later target keep their bytes"
    );
}

#[test]
fn a_receipt_in_a_directory_that_takes_the_store_s_name_behind_the_last_store_check_is_refused_and_keeps_its_bytes()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-store-renamed-in");
    let store = state.join(STORE_DIR);
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    fs::write(store.join("shard-0"), b"a shard record").unwrap();
    let next = state.with_extension("store-next");
    fs::DirBuilder::new().mode(0o700).create(&next).unwrap();
    fs::write(next.join("shard-0"), b"another shard record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&next).unwrap();
    let receipt = held.anchored().join("shard-0");
    let away = state.with_extension("store-away");
    let (at, moved, taken) = (store.clone(), away.clone(), next.clone());
    BEHIND_STILL_STORE.set(Some(Box::new(move || {
        fs::rename(&at, &moved).unwrap();
        fs::rename(&taken, &at).unwrap();
    })));
    let refused = open_receipt(&receipt, &lock).err();
    let ran = BEHIND_STILL_STORE.take().is_none();
    if ran {
        fs::rename(&store, &next).unwrap();
        fs::rename(&away, &store).unwrap();
    }
    let kept = [next.join("shard-0"), store.join("shard-0")].map(|path| fs::read(path).ok());
    drop(held);
    drop(lock);
    fs::remove_file(next.join("shard-0")).unwrap();
    fs::remove_dir(&next).unwrap();
    remove(&state);
    assert!(
        ran,
        "premise: the receipt's directory took the store's name behind the last store check"
    );
    assert_eq!(
        refused,
        Some(format!(
            "KESTRIKE_SOAK_RECEIPT names the {STORE_DIR}/shard-0 record"
        )),
        "the directory that the store's name reaches at the placement check refuses a receipt opened in it"
    );
    assert_eq!(
        kept,
        [
            Some(b"another shard record".to_vec()),
            Some(b"a shard record".to_vec())
        ],
        "the receipt and the scanned store's record keep their bytes"
    );
}

#[test]
fn a_fifo_at_a_reserved_name_in_the_locked_directory_is_refused_by_its_opened_parent() {
    let state = state("receipt-reserved-fifo");
    fs::create_dir(state.join(STORE_DIR)).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let aside = state.with_extension("fifo-aside");
    let mut results = Vec::new();
    for (name, listed) in [("Soak-Store", false), (MAPPINGS_NAME, true)] {
        let fifo = state.join(name);
        make_fifo(&fifo);
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        if listed {
            let (at, moved) = (fifo.clone(), aside.clone());
            BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
            let (at, moved) = (fifo.clone(), aside.clone());
            BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
        }
        let refused = open_receipt(&fifo, &lock).err();
        let ran = BEHIND_OPEN.take().is_none() && BEHIND_ALIAS.take().is_none();
        drop(reader);
        fs::remove_file(&fifo).unwrap();
        results.push((name, refused, ran));
    }
    drop(lock);
    remove(&state);
    for (name, refused, ran) in results {
        assert!(ran, "{name}: premise: each armed hook ran");
        assert_eq!(
            refused,
            Some(format!("KESTRIKE_SOAK_RECEIPT names the {name} record")),
            "{name}: the opened parent and the reserved name refuse the FIFO"
        );
    }
}

#[test]
fn a_dangling_link_at_a_listed_fixed_name_refuses_a_receipt_that_an_absent_fixed_name_lets_open() {
    let state = state("receipt-fixed-dangling");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::write(&receipt, b"a receipt").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let shown = lock.state_dir().join(MAPPINGS_NAME);
    let absent = open_receipt(&receipt, &lock).map(drop);
    std::os::unix::fs::symlink(state.join("nowhere"), state.join(MAPPINGS_NAME)).unwrap();
    let dangling = open_receipt(&receipt, &lock).map(drop);
    drop(lock);
    fs::remove_file(&receipt).unwrap();
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    assert_eq!(absent, Ok(()), "an absent fixed record is no match");
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        dangling,
        Err(format!("receipt: {}: {missing}", shown.display())),
        "a listed fixed name whose link dangles refuses the receipt"
    );
}

#[test]
fn a_fixed_record_whose_read_behind_its_pin_answers_not_found_refuses_the_receipt() {
    let state = state("receipt-fixed-unread");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::write(&receipt, b"a receipt").unwrap();
    fs::write(state.join(MAPPINGS_NAME), b"a record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let shown = lock.state_dir().join(MAPPINGS_NAME);
    let plain = open_receipt(&receipt, &lock).map(drop);
    let operations = ["statx", "fstat"];
    let refused = operations.map(|operation| {
        let mut placed = operation == "statx";
        crate::bind::STAND_IN_READ.set(Some(Box::new(move |asked, opened| {
            let ours = opened.to_string() == MAPPINGS_NAME;
            let failed = ours && asked == operation && placed;
            placed |= ours && asked == "statx";
            failed.then_some(libc::ENOENT)
        })));
        let opened = open_receipt(&receipt, &lock).map(drop);
        crate::bind::STAND_IN_READ.set(None);
        opened
    });
    drop(lock);
    let kept = fs::read(&receipt).unwrap();
    fs::remove_file(&receipt).unwrap();
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    assert_eq!(
        plain,
        Ok(()),
        "premise: the receipt opens beside the record"
    );
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    let expected = operations.map(|operation| {
        Err(format!(
            "receipt: {}: {operation} of {MAPPINGS_NAME} behind its open: {missing}",
            shown.display()
        ))
    });
    assert_eq!(refused, expected, "[the mount read, the metadata read]");
    assert_eq!(kept, b"a receipt", "the receipt's bytes");
}

/// `BEHIND_OPEN` moves a fixed record or its staging file out of the state directory ahead of the fixed-name
/// probes, and `BEHIND_FIXED` puts it back between those probes and the state listing. The receipt is a hard link
/// in another directory, so its parent and its resolved path stand outside the state, and the state listing alone
/// reaches the record.
#[test]
fn a_fixed_record_back_at_its_name_for_the_state_listing_refuses_an_outside_link_and_keeps_its_bytes()
 {
    let state = state("receipt-fixed-listed");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let aside = state.with_extension("record-aside");
    let receipt = outside.join("receipt");
    let mut results = Vec::new();
    for fixed in FIXED {
        let names = [
            fixed.to_owned(),
            format!("{fixed}{STAGING_SUFFIX}"),
            format!("{fixed}.t\u{ad}mp"),
            format!("{fixed}.tmp\u{200b}"),
        ];
        for name in names {
            let record = state.join(&name);
            fs::write(&record, b"a fixed record").unwrap();
            fs::hard_link(&record, &receipt).unwrap();
            let (at, moved) = (record.clone(), aside.clone());
            BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
            let (at, moved) = (record.clone(), aside.clone());
            BEHIND_FIXED.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
            let refused = open_receipt(&receipt, &lock).err();
            let aside_ran = BEHIND_OPEN.take().is_none();
            let back = match BEHIND_FIXED.take() {
                None => true,
                Some(restore) => {
                    if aside_ran {
                        restore();
                    }
                    false
                }
            };
            let kept = fs::read(&record).ok();
            fs::remove_file(&receipt).unwrap();
            fs::remove_file(&record).unwrap();
            results.push((name, refused, aside_ran && back, kept));
        }
    }
    drop(lock);
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    for (name, refused, moved, kept) in results {
        assert!(
            moved,
            "{name}: premise: the record stood aside at its probe and back for the listing"
        );
        assert_eq!(
            refused,
            Some(format!("KESTRIKE_SOAK_RECEIPT names the {name} record")),
            "{name}: the listed record's inode refuses the receipt"
        );
        assert_eq!(
            kept.as_deref(),
            Some(&b"a fixed record"[..]),
            "{name}: the record keeps its bytes"
        );
    }
}

#[test]
fn an_outside_symbolic_link_to_a_record_moved_aside_around_the_scan_is_refused_and_the_record_keeps_its_bytes()
 {
    let state = state("receipt-symlink-aside");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let unrelated = outside.join("unrelated");
    let lock = OwnerLock::acquire(&state).unwrap();
    let aside = state.with_extension("record-aside");
    let receipt = outside.join("receipt");
    let rows = [
        (store.join("shard-0"), Some(format!("{STORE_DIR}/shard-0"))),
        (state.join(MAPPINGS_NAME), Some(MAPPINGS_NAME.to_owned())),
        (state.join(REFUSAL), Some(REFUSAL.to_owned())),
        (unrelated, None),
    ];
    let mut results = Vec::new();
    for (record, name) in rows {
        fs::write(&record, b"a record").unwrap();
        std::os::unix::fs::symlink(&record, &receipt).unwrap();
        let (at, moved) = (record.clone(), aside.clone());
        BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
        let (at, moved) = (record.clone(), aside.clone());
        BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
        let opened = open_receipt(&receipt, &lock).map(drop);
        let aside_ran = BEHIND_OPEN.take().is_none();
        let back = match BEHIND_ALIAS.take() {
            None => true,
            Some(restore) => {
                if aside_ran {
                    restore();
                }
                false
            }
        };
        let kept = fs::read(&record).ok();
        fs::remove_file(&receipt).unwrap();
        fs::remove_file(&record).unwrap();
        results.push((record, name, opened, aside_ran && back, kept));
    }
    drop(lock);
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    for (record, name, opened, moved, kept) in results {
        let shown = record.display();
        assert!(
            moved,
            "{shown}: premise: the target stood aside through the scan and back for the last checks"
        );
        match name {
            Some(name) => {
                assert_eq!(
                    opened,
                    Err(format!("KESTRIKE_SOAK_RECEIPT names the {name} record")),
                    "{shown}: the resolved entry's parent and name refuse the receipt"
                );
                assert_eq!(
                    kept.as_deref(),
                    Some(&b"a record"[..]),
                    "{shown}: the record keeps its bytes"
                );
            }
            None => {
                assert_eq!(
                    opened,
                    Ok(()),
                    "{shown}: a link to a file outside the state opens"
                );
                assert_eq!(
                    kept.as_deref(),
                    Some(&b"a record"[..]),
                    "{shown}: the opened file keeps its bytes behind the open"
                );
            }
        }
    }
}

#[test]
fn still_store_refuses_a_file_at_the_store_name_behind_a_scan_that_listed_the_store() {
    let state = state("receipt-store-filed");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    let outside = state.with_extension("receipt");
    fs::write(&outside, b"a receipt").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let scanned = alias(&lock, &fs::metadata(&outside).unwrap(), &outside);
    let aside = state.with_extension("store-aside");
    fs::rename(&store, &aside).unwrap();
    fs::write(&store, b"no directory").unwrap();
    let checked = match &scanned {
        Ok(Some(scanned)) => Some(still_store(&lock, Some(scanned))),
        _ => None,
    };
    drop(scanned);
    drop(lock);
    fs::remove_file(&store).unwrap();
    fs::remove_dir(&aside).unwrap();
    fs::remove_file(&outside).unwrap();
    remove(&state);
    assert_eq!(
        checked,
        Some(Err(store_lookup(std::io::ErrorKind::NotADirectory.into()))),
        "premise: the scan listed the store; still_store reports the lookup of a file at the store's name"
    );
}

#[test]
fn an_existing_receipt_at_another_case_of_a_reserved_name_is_refused_and_a_same_named_file_elsewhere_opens()
 {
    let state = state("receipt-existing-case");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let names = [
        ("Authority".to_owned(), AUTHORITY_NAME.to_owned()),
        (
            format!("{HOST_KEY_NAME}{STAGING_SUFFIX}").to_ascii_uppercase(),
            format!("{HOST_KEY_NAME}{STAGING_SUFFIX}"),
        ),
        ("Soak-Store".to_owned(), STORE_DIR.to_owned()),
    ];
    let mut results = Vec::new();
    for (name, canonical) in names {
        let inside = state.join(&name);
        let beside = outside.join(&name);
        fs::write(&inside, b"an existing file").unwrap();
        fs::write(&beside, b"an existing file").unwrap();
        let apart = fs::symlink_metadata(state.join(&canonical))
            .err()
            .map(|error| error.kind());
        let store = (canonical == STORE_DIR).then(|| state.join(STORE_DIR));
        if let Some(store) = &store {
            fs::create_dir(store).unwrap();
        }
        let refused = open_receipt(&inside, &lock).err();
        let kept = fs::read(&inside).ok();
        let opened = open_receipt(&beside, &lock).map(drop);
        let standing = fs::read(&beside).ok();
        if let Some(store) = &store {
            fs::remove_dir(store).unwrap();
        }
        fs::remove_file(&inside).unwrap();
        fs::remove_file(&beside).unwrap();
        results.push((name, apart, refused, kept, opened, standing));
    }
    drop(lock);
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    for (name, apart, refused, kept, opened, standing) in results {
        assert_eq!(
            apart,
            Some(std::io::ErrorKind::NotFound),
            "{name}: premise: the scratch directory tells the spellings apart"
        );
        assert_eq!(
            refused,
            Some(format!("KESTRIKE_SOAK_RECEIPT names the {name} record")),
            "{name}: an existing receipt at a reserved spelling in the locked directory"
        );
        assert_eq!(
            kept.as_deref(),
            Some(&b"an existing file"[..]),
            "{name}: the refused file keeps its bytes"
        );
        assert_eq!(
            opened,
            Ok(()),
            "{name}: the same name outside the state opens"
        );
        assert_eq!(
            standing.as_deref(),
            Some(&b"an existing file"[..]),
            "{name}: and keeps its bytes behind the open"
        );
    }
}

#[test]
fn a_receipt_in_another_owner_s_store_or_at_a_reserved_name_of_its_state_directory_is_refused_and_one_alone_in_its_directory_opens()
 {
    use std::os::unix::fs::DirBuilderExt;
    let [state, other] = ["receipt-own-owner", "receipt-other-owner"].map(state);
    drop(Held::acquire(&other).unwrap());
    let store = other.join(STORE_DIR);
    let [outside, restored, alone, filed, linked, barred] =
        ["receipts", "restored", "alone", "filed", "linked", "barred"]
            .map(|name| state.with_extension(name));
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    for directory in [&outside, &restored, &alone, &filed, &linked, &barred] {
        fs::create_dir(directory).unwrap();
    }
    for record in ["shard-1", "watermark"] {
        fs::create_dir(filed.join(record)).unwrap();
    }
    fs::create_dir(barred.join("bind.lock")).unwrap();
    let standing = [
        store.join("shard-1"),
        restored.join("watermark"),
        other.join("mappings"),
        alone.join("authority"),
        filed.join("receipt"),
        barred.join("mappings"),
    ];
    for file in &standing {
        fs::write(file, b"an existing file").unwrap();
    }
    std::os::unix::fs::symlink(&standing[0], outside.join("link")).unwrap();
    std::os::unix::fs::symlink(linked.join("absent"), linked.join("watermark")).unwrap();
    let listed = |directory: &Path| {
        let mut names: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let directories = [
        &store, &outside, &restored, &other, &alone, &filed, &linked, &barred,
    ];
    let before = directories.map(|directory| listed(directory));
    let rows = [
        ("by its own name", standing[0].clone()),
        ("through a link", outside.join("link")),
        ("at the staging name beside it", store.join("shard-1.tmp")),
        ("beside a watermark alone", restored.join("receipt")),
        ("at a state directory's record", standing[2].clone()),
        ("alone in its directory", standing[3].clone()),
        (
            "beside directories at a store's two names",
            standing[4].clone(),
        ),
        (
            "beside a link to no entry at a store's name",
            linked.join("receipt"),
        ),
        (
            "at a reserved name beside a directory at the lock's name",
            standing[5].clone(),
        ),
    ];
    let lock = Held::acquire(&state).unwrap();
    let opened = rows.map(|(row, path)| (row, open_receipt(&path, &lock).map(drop)));
    drop(lock);
    let after = directories.map(|directory| listed(directory));
    let kept = standing.each_ref().map(|file| fs::read(file).ok());
    for directory in [&outside, &restored, &alone, &filed, &linked, &barred] {
        fs::remove_dir_all(directory).unwrap();
    }
    remove(&other);
    remove(&state);
    let named = |record: &str| Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
    assert_eq!(
        opened,
        [
            ("by its own name", named("soak-store/shard-1")),
            ("through a link", named("soak-store/shard-1")),
            (
                "at the staging name beside it",
                named("soak-store/shard-1.tmp")
            ),
            ("beside a watermark alone", named("soak-store/receipt")),
            ("at a state directory's record", named("mappings")),
            ("alone in its directory", Ok(())),
            ("beside directories at a store's two names", Ok(())),
            (
                "beside a link to no entry at a store's name",
                named("soak-store/receipt")
            ),
            (
                "at a reserved name beside a directory at the lock's name",
                Ok(())
            ),
        ],
        "a receipt in a directory that holds a shard record or a watermark, or at a reserved name beside a lock file, replaces another owner's record"
    );
    assert_eq!(after, before, "no open makes or removes an entry");
    assert_eq!(kept, [(); 6].map(|()| Some(b"an existing file".to_vec())));
}

/// An open looks at each of three names in the receipt's directory twice: for the entry's own place, and for the
/// place its target resolves to, which is the same directory here. Each trial fails one of the two looks, and the
/// open ends at that look: the count of looks is the failed one's place, so neither look stands in for the other.
#[test]
fn a_receipt_whose_directory_fails_the_look_at_a_record_s_name_is_refused_and_keeps_its_bytes() {
    let state = state("receipt-look-fails");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::write(&receipt, b"a receipt").unwrap();
    let lock = Held::acquire(&state).unwrap();
    let marks = [LOCK_NAME.to_owned(), "watermark".to_owned(), shard_record()];
    let results = marks.map(|mark| {
        let entry = outside.join(&mark);
        fs::create_dir(&entry).unwrap();
        let trials = [None, Some(1), Some(2)].map(|failing| {
            let looks = std::rc::Rc::new(std::cell::Cell::new(0));
            let (seen, looked) = (std::rc::Rc::clone(&looks), mark.clone());
            crate::bind::STAND_IN_READ.set(Some(Box::new(move |asked, opened| {
                if asked != "fstat" || opened.to_string() != looked {
                    return None;
                }
                seen.set(seen.get() + 1);
                (Some(seen.get()) == failing).then_some(libc::EIO)
            })));
            let opened = open_receipt(&receipt, &lock).map(drop);
            crate::bind::STAND_IN_READ.set(None);
            (opened, looks.get(), fs::read(&receipt).unwrap())
        });
        fs::remove_dir(&entry).unwrap();
        (mark, trials)
    });
    drop(lock);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    let unread = std::io::Error::from_raw_os_error(libc::EIO);
    for (mark, trials) in results {
        let refused = || Err(format!("receipt: {unread}"));
        let bytes = || b"a receipt".to_vec();
        assert_eq!(
            trials,
            [
                (Ok(()), 2, bytes()),
                (refused(), 1, bytes()),
                (refused(), 2, bytes())
            ],
            "{mark}: (the open, its looks at the name, the receipt's bytes) with no look failing, where a \
             directory at the name marks nothing, with the entry's failing and with the resolved target's failing"
        );
    }
}

/// The soak store tells its own directory by a file at either of two names. A receipt placed at one of them would
/// mark its directory as a store, and each later open of that receipt would be refused, so the first open refuses
/// the name in every directory and makes no entry. Another name in the same directory opens twice.
#[test]
fn a_receipt_at_a_name_that_marks_a_store_is_refused_at_its_first_open_in_an_empty_directory() {
    let state = state("receipt-named-as-a-mark");
    let lock = Held::acquire(&state).unwrap();
    let outside = state.with_extension("receipts");
    let opened = ["watermark".to_owned(), shard_record(), "receipt".to_owned()].map(|name| {
        fs::create_dir(&outside).unwrap();
        let path = outside.join(&name);
        let opens = [(); 2].map(|()| open_receipt(&path, &lock).map(drop));
        let made = fs::read_dir(&outside).unwrap().count();
        fs::remove_dir_all(&outside).unwrap();
        (name, opens, made)
    });
    drop(lock);
    remove(&state);
    let named = |name: &str| {
        let line = format!("KESTRIKE_SOAK_RECEIPT names the soak-store/{name} record");
        [Err(line.clone()), Err(line)]
    };
    assert_eq!(
        opened,
        [
            ("watermark".to_owned(), named("watermark"), 0),
            (shard_record(), named(&shard_record()), 0),
            ("receipt".to_owned(), [Ok(()), Ok(())], 1),
        ],
        "(the name, its first and its second open, the directory's entries behind both)"
    );
}

#[test]
fn a_listed_record_missing_at_its_lookup_refuses_a_receipt_that_links_it_and_keeps_its_bytes() {
    type Hook = &'static std::thread::LocalKey<std::cell::Cell<Option<Box<dyn FnOnce()>>>>;
    let state = state("receipt-listed-missing");
    let store = state.join(STORE_DIR);
    fs::create_dir(&store).unwrap();
    fs::write(store.join("shard-0"), b"a shard record").unwrap();
    fs::write(state.join(REFUSAL), RECORD).unwrap();
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let shown = lock.state_dir().to_path_buf();
    let aside = state.with_extension("record-aside");
    let rows: [(Hook, std::path::PathBuf, std::path::PathBuf); 2] = [
        (
            &BEHIND_STATE_LISTING,
            state.join(REFUSAL),
            shown.join(REFUSAL),
        ),
        (
            &BEHIND_STORE_LISTING,
            store.join("shard-0"),
            shown.join(STORE_DIR).join("shard-0"),
        ),
    ];
    let mut results = Vec::new();
    for (hook, record, named) in rows {
        let receipt = outside.join("receipt");
        fs::hard_link(&record, &receipt).unwrap();
        let before = fs::read(&record).unwrap();
        let (at, moved) = (record.clone(), aside.clone());
        hook.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
        let (at, moved) = (record.clone(), aside.clone());
        BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
        let refused = open_receipt(&receipt, &lock).err();
        let moved = hook.take().is_none();
        if let Some(restore) = BEHIND_ALIAS.take() {
            restore();
        }
        let kept = fs::read(&record).unwrap() == before;
        fs::remove_file(&receipt).unwrap();
        results.push((named, refused, moved, kept));
    }
    drop(lock);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    for (named, refused, moved, kept) in results {
        let shown = named.display();
        assert!(
            moved,
            "{shown}: premise: the listed record stood aside at its lookup"
        );
        assert_eq!(
            refused,
            Some(format!("receipt: {shown}: {missing}")),
            "{shown}: a listed name that its lookup finds absent refuses the receipt"
        );
        assert!(kept, "{shown}: the record keeps its bytes");
    }
}

#[test]
fn a_receipt_is_refused_where_the_store_s_presence_or_kind_at_the_last_check_differs_from_the_scan()
{
    use std::os::unix::fs::DirBuilderExt;
    type Swap = fn(&Path, &Path);
    let appears: Swap = |at, moved| fs::rename(moved, at).unwrap();
    let vanishes: Swap = |at, moved| fs::rename(at, moved).unwrap();
    let filed: Swap = |at, moved| {
        fs::rename(at, moved).unwrap();
        fs::write(at, b"a regular file").unwrap();
    };
    let mut results = Vec::new();
    for (case, inside, swap, expected) in [
        ("absent at the scan", true, appears, store_moved()),
        ("absent at the last check", false, vanishes, store_moved()),
        (
            "a file at the last check",
            false,
            filed,
            no_store_directory(),
        ),
    ] {
        let state = state("receipt-store-presence");
        let store = state.join(STORE_DIR);
        fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
        fs::write(store.join("shard-0"), b"a shard record").unwrap();
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let receipt = if inside {
            store.join("shard-0")
        } else {
            fs::write(outside.join("receipt"), b"an earlier receipt").unwrap();
            outside.join("receipt")
        };
        let before = fs::read(&receipt).unwrap();
        let aside = state.with_extension("store-aside");
        let lock = OwnerLock::acquire(&state).unwrap();
        if inside {
            let (at, moved) = (store.clone(), aside.clone());
            BEHIND_PARENT.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
        }
        let (at, moved) = (store.clone(), aside.clone());
        BEHIND_ALIAS.set(Some(Box::new(move || swap(&at, &moved))));
        let refused = open_receipt(&receipt, &lock).err();
        let swapped = BEHIND_PARENT.take().is_none() && BEHIND_ALIAS.take().is_none();
        drop(lock);
        let kept = fs::read(&receipt).ok() == Some(before);
        if fs::symlink_metadata(&aside).is_ok() {
            let _file = fs::remove_file(&store);
            fs::rename(&aside, &store).unwrap();
        }
        let record = fs::read(store.join("shard-0")).unwrap();
        fs::remove_dir_all(&outside).unwrap();
        remove(&state);
        results.push((case, refused, expected, swapped, kept, record));
    }
    for (case, refused, expected, swapped, kept, record) in results {
        assert!(swapped, "{case}: premise: each hook ran");
        assert_eq!(refused, Some(expected), "{case}");
        assert!(kept, "{case}: the receipt keeps its bytes");
        assert_eq!(
            record, b"a shard record",
            "{case}: the store's record keeps its bytes"
        );
    }
}

/// The name `bind::authority::refusal_name` gives one binding and key incarnation; the name of every retained
/// refusal record starts with `authority-refused-`.
const REFUSAL: &str =
    "authority-refused-72e3efb853a82d9dae7c93ba4a9e299f5b401c038022d432b7ac05e53fb0b280";
const RECORD: &[u8] = b"the retained refusal record";

/// A retained refusal record is a state record, the durable exclusion that later starts of its binding and key
/// incarnation read: a receipt that names it is refused, the refusal names the record, and the refused open leaves
/// the record's bytes. The mark of the boot is refused the same way at its name, and so is an entry at a name a
/// removal of the mark sets one aside under, in another ASCII case: each keeps the boot's id it holds.
#[test]
fn a_receipt_naming_a_retained_refusal_record_is_refused_and_the_record_survives() {
    let state = state("receipt-refusal-record");
    let mut results = Vec::new();
    for (name, bytes) in [
        (REFUSAL.to_owned(), RECORD),
        (
            other_case(REFUSAL, "AUTHORITY-Refused-"),
            &b"the cased refusal record"[..],
        ),
        (
            "cell-unstopped".to_owned(),
            &b"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"[..],
        ),
        (
            "CELL-UNSTOPPED.4242.aside".to_owned(),
            &b"f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f"[..],
        ),
    ] {
        let record = state.join(&name);
        fs::write(&record, bytes).unwrap();
        let refusal = open(&record, &state).err();
        results.push((name, bytes, refusal, fs::read(&record).unwrap()));
        fs::remove_file(&record).unwrap();
    }
    remove(&state);
    for (name, bytes, refusal, kept) in results {
        let named = format!("KESTRIKE_SOAK_RECEIPT names the {name} record");
        assert_eq!(
            (refusal, kept.as_slice()),
            (Some(named), bytes),
            "the receipt at {name} is refused with the record's name and leaves its bytes"
        );
    }
}

#[test]
fn a_receipt_naming_an_existing_staging_file_of_a_fixed_record_is_refused_and_the_file_survives() {
    let state = state("receipt-fixed-staging");
    let mut results = Vec::new();
    for record in ["mappings", "host.key", "assignment", "authority"] {
        let name = format!("{record}.tmp");
        let staging = state.join(&name);
        fs::write(&staging, RECORD).unwrap();
        let refusal = open(&staging, &state).err();
        results.push((name, refusal, fs::read(&staging).unwrap()));
        fs::remove_file(&staging).unwrap();
    }
    remove(&state);
    for (name, refusal, kept) in results {
        let named = format!("KESTRIKE_SOAK_RECEIPT names the {name} record");
        assert_eq!(
            (refusal, kept.as_slice()),
            (Some(named), RECORD),
            "the receipt at {name} is refused with the staging file's name and leaves its bytes"
        );
    }
}

#[test]
fn a_receipt_naming_the_record_a_retained_refusal_wrote_is_refused_and_the_record_survives() {
    use crate::bind::authority_tests::{Setup, fresh_records, marker_path};
    use crate::failover::assignment_tests::record;
    use crate::failover::fresh::LocalRecords;
    let setup = Setup::new();
    fresh_records(&setup).retain_refusal(&record()).unwrap();
    let retained = marker_path(&setup, &record());
    let written = fs::read(&retained).unwrap();

    let refusal = open_receipt(&retained, &setup.lock).err();

    let kept = fs::read(&retained).unwrap();
    assert!(
        refusal.is_some(),
        "the soak refuses a receipt that names the record a retained refusal wrote"
    );
    assert!(!written.is_empty(), "the writer gave the record its bytes");
    assert_eq!(kept, written, "the refused open leaves the record's bytes");
}

/// The refusal matches a record by device and inode, whatever the receipt's name: a hard link and a symbolic link
/// named `receipt` in another directory, to a retained refusal record or to the atomic writer's staging file of
/// one, are refused as the record's own name is, and each refusal names the file the receipt links. A link to
/// the mark of the boot, or to an entry that a removal of the mark set aside, is refused the same way.
#[test]
fn a_receipt_linking_a_retained_refusal_record_or_its_staging_file_is_refused() {
    let state = state("receipt-refusal-link");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    let mut results = Vec::new();
    for name in [
        REFUSAL.to_owned(),
        format!("{REFUSAL}.tmp"),
        REFUSAL.replacen("authority", "author\u{ad}ity", 1),
        "cell-unstopped".to_owned(),
        "cell-unstopped.4242.aside".to_owned(),
    ] {
        let record = state.join(&name);
        for link in ["hard", "symbolic"] {
            fs::write(&record, RECORD).unwrap();
            if link == "hard" {
                fs::hard_link(&record, &receipt).unwrap();
            } else {
                std::os::unix::fs::symlink(&record, &receipt).unwrap();
            }
            let refusal = open(&receipt, &state).err();
            results.push((link, name.clone(), refusal, fs::read(&record).unwrap()));
            fs::remove_file(&receipt).unwrap();
        }
    }
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    for (link, name, refusal, kept) in results {
        assert!(
            refusal.is_some(),
            "the soak refuses a {link} link to the record or the staging file {name}"
        );
        let refusal = refusal.unwrap();
        assert!(
            refusal.contains(&format!("{name} record")),
            "the refusal of a {link} link names {name}: {refusal}"
        );
        assert_eq!(kept, RECORD, "{name} keeps its bytes behind a {link} link");
    }
}

/// The alias check compares the receipt's own file with each retained refusal record: a receipt under another name
/// beside a record is another file, so it opens and the record keeps its bytes.
#[test]
fn a_receipt_beside_a_retained_refusal_record_opens_and_the_record_survives() {
    let state = state("receipt-beside-refusal");
    let record = state.join(REFUSAL);
    fs::write(&record, RECORD).unwrap();

    let refusal = open(&state.join("receipt"), &state).err();

    let kept = fs::read(&record).unwrap();
    remove(&state);
    assert_eq!(
        refusal, None,
        "the soak opens a receipt that is another file beside a retained refusal record"
    );
    assert_eq!(kept, RECORD, "the open leaves the record's bytes");
}

/// A single-reach hold file and its staging file carry the hold's prefix. A receipt that names one, or links one
/// from another directory, is refused with the file's name and the file keeps its bytes; a receipt beside one opens.
#[test]
fn a_receipt_naming_or_linking_a_hold_file_or_its_staging_file_is_refused_and_the_file_survives() {
    use crate::bind::authority_tests::{hold_path, owner_records, owner_setup};
    use crate::failover::single_reach::HoldRecords;
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    owner_records(&setup).hold(&own).unwrap();
    let hold = hold_path(&setup, &own);
    let written = fs::read(&hold).unwrap();
    assert!(!written.is_empty(), "the writer gave the hold its bytes");
    let staging = hold.with_extension("tmp");
    fs::write(&staging, RECORD).unwrap();
    let cased = setup.state.join(other_case(
        hold.file_name().unwrap().to_str().unwrap(),
        "Authority-UNCONFIRMED-",
    ));
    let created = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&cased);
    std::io::Write::write_all(
        &mut created
            .expect("the scratch directory folds no case, so the other spelling is a new file"),
        RECORD,
    )
    .unwrap();
    let outside = setup.state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    let mut results = Vec::new();
    for (file, bytes) in [
        (&hold, written.as_slice()),
        (&staging, RECORD),
        (&cased, RECORD),
    ] {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        results.push((name.clone(), "name", open_receipt(file, &setup.lock).err()));
        fs::hard_link(file, &receipt).unwrap();
        results.push((
            name.clone(),
            "hard link",
            open_receipt(&receipt, &setup.lock).err(),
        ));
        fs::remove_file(&receipt).unwrap();
        std::os::unix::fs::symlink(file, &receipt).unwrap();
        results.push((
            name,
            "symbolic link",
            open_receipt(&receipt, &setup.lock).err(),
        ));
        fs::remove_file(&receipt).unwrap();
        assert_eq!(fs::read(file).unwrap(), bytes, "the file keeps its bytes");
    }
    let beside = open_receipt(&setup.state.join("receipt"), &setup.lock).err();
    fs::remove_dir_all(&outside).unwrap();
    for (name, through, refusal) in results {
        let refusal = refusal.unwrap_or_else(|| panic!("a receipt by {through} of {name} opened"));
        assert!(
            refusal.contains(&format!("{name} record")),
            "the refusal by {through} names {name}: {refusal}"
        );
    }
    assert_eq!(beside, None, "a receipt beside a hold file opens");
}

/// The state directory reserves both the hold name and its `.tmp` staging name, even when those paths are absent.
#[test]
fn a_receipt_naming_an_absent_hold_path_is_refused_and_creates_no_file() {
    use crate::bind::authority_tests::{hold_files, hold_path, owner_setup};
    let setup = owner_setup();
    let hold = hold_path(&setup, &crate::failover::fresh::tests::local_record());
    let name = hold.file_name().unwrap().to_string_lossy().into_owned();
    let outside = setup.state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let link = outside.join("state");
    std::os::unix::fs::symlink(&setup.state, &link).unwrap();
    let cased = other_case(&name, "Authority-UNCONFIRMED-");
    let entries = fs::read_dir(&setup.state).unwrap().count();
    for path in [
        hold.clone(),
        hold.with_extension("tmp"),
        link.join(&name),
        link.join(&name).with_extension("tmp"),
        setup.state.join(&cased),
        setup.state.join(&cased).with_extension("tmp"),
        link.join(&cased),
    ] {
        let (refusal, stages) = staging(|| open_receipt(&path, &setup.lock));
        let refusal = refusal.expect_err("a receipt at an absent hold name is refused");
        let named = path.file_name().unwrap().to_string_lossy();
        assert_eq!(
            refusal,
            format!("KESTRIKE_SOAK_RECEIPT names the {named} record")
        );
        assert_eq!(
            stages, 0,
            "{path:?}: the refusal came ahead of any staged file"
        );
        assert_eq!(hold_files(&setup), 0, "the refused open created no entry");
        assert_eq!(
            fs::read_dir(&setup.state).unwrap().count(),
            entries,
            "{path:?}: the refused open created no entry"
        );
    }
    let beside = open_receipt(&outside.join(&name), &setup.lock);
    let beside_cased = open_receipt(&outside.join(&cased), &setup.lock);
    fs::remove_dir_all(&outside).unwrap();
    assert!(
        beside.is_ok(),
        "the same name in another directory opens: {beside:?}"
    );
    assert!(
        beside_cased.is_ok(),
        "the name's other case in another directory opens: {beside_cased:?}"
    );
}

fn other_case(name: &str, prefix: &str) -> String {
    assert!(name[..prefix.len()].eq_ignore_ascii_case(prefix));
    format!("{prefix}{}", &name[prefix.len()..])
}

#[test]
fn a_receipt_naming_an_absent_reserved_name_is_refused_and_creates_no_file() {
    let state = state("receipt-reserved-absent");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let names = reserved_names();
    let mut results = Vec::new();
    for name in &names {
        let (refusal, stages) = staging(|| open(&state.join(name), &state));
        let entries = records(&state);
        let (beside, control) = staging(|| open(&outside.join(name), &state).err());
        results.push((name, refusal.err(), [stages, control], entries, beside));
    }
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    for (name, refusal, stages, entries, beside) in results {
        assert_eq!(
            refusal,
            Some(format!("KESTRIKE_SOAK_RECEIPT names the {name} record")),
            "a receipt at the absent name {name} is refused"
        );
        assert_eq!(
            stages,
            [0, 1],
            "{name}: the files staged by (the refused open, the open of the same name in another directory)"
        );
        assert_eq!(entries, 0, "{name}: the refused open created no entry");
        assert_eq!(
            beside, None,
            "{name}: the same name in another directory opens"
        );
    }
}

fn reserved_names() -> Vec<String> {
    let mut names = Vec::new();
    for record in ["mappings", "host.key", "assignment", "authority", REFUSAL] {
        names.extend([record.to_owned(), format!("{record}.tmp")]);
    }
    names.extend([
        "Authority".to_owned(),
        "HOST.KEY.TMP".to_owned(),
        "mappings.t\u{ad}mp".to_owned(),
        "authority.tmp\u{200b}".to_owned(),
        "assignment.TMP.".to_owned(),
        REFUSAL.replacen("authority", "author\u{ad}ity", 1),
        format!("\u{200b}{}", other_case(REFUSAL, "AUTHORITY-Refused-")),
        "Authority-Unconf\u{ad}irmed-0f".to_owned(),
        other_case(REFUSAL, "AUTHORITY-Refused-"),
        format!("{}.tmp", other_case(REFUSAL, "AUTHORITY-Refused-")),
        // A regular file named `STORE_DIR` would occupy the path the soak store needs as a directory.
        STORE_DIR.to_owned(),
        "Soak-Store".to_owned(),
        // The mark of the boot, and a name a removal of the mark sets an entry aside under.
        "cell-unstopped".to_owned(),
        "Cell-Unstopped.4242.aside".to_owned(),
    ]);
    names
}

#[test]
fn a_receipt_at_the_staging_name_of_a_record_that_is_no_fixed_record_opens() {
    let state = state("receipt-distinct-stem");
    let names = [
        "mappings\u{e9}.tmp",
        "\u{e9}authority.TMP",
        "host\u{e9}.key.tmp.",
        "assignments.tmp",
    ];
    let mut results = Vec::new();
    for name in names {
        let receipt = state.join(name);
        let opened = open(&receipt, &state).map(drop);
        let listed: Vec<_> = fs::read_dir(&state)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|entry| entry != "bind.lock")
            .collect();
        results.push((name, opened, listed));
        let _removed = fs::remove_file(&receipt);
    }
    remove(&state);
    for (name, opened, listed) in results {
        assert_eq!(
            (opened, listed),
            (Ok(()), vec![std::ffi::OsString::from(name)]),
            "(the open of a receipt at {name}, the entries of the state directory beside the lock)"
        );
    }
}

#[test]
fn a_receipt_at_a_dangling_link_to_an_absent_reserved_name_is_refused_and_creates_no_file() {
    let state = state("receipt-reserved-link");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let link = outside.join("receipt");
    let ordinary = outside.join("absent");
    let targets = (reserved_names().into_iter())
        .map(|name| (state.join(&name), name))
        .chain([(ordinary.clone(), "a name beside the link".to_owned())]);
    let mut results = Vec::new();
    for (target, name) in targets {
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let (refusal, stages) = staging(|| open(&link, &state).err());
        let entries = records(&state);
        let absent = lookup(&target);
        let still_link = fs::symlink_metadata(&link).map(|entry| entry.file_type().is_symlink());
        still_link.is_ok().then(|| fs::remove_file(&link).unwrap());
        results.push((name, refusal, stages, entries, absent, still_link.ok()));
    }
    let _ = fs::remove_file(&ordinary);
    fs::remove_dir(&outside).unwrap();
    remove(&state);
    let expected = cannot(&link, libc::EEXIST);
    for (name, refusal, stages, entries, absent, still_link) in results {
        assert_eq!(
            (refusal, stages),
            (Some(expected.clone()), 0),
            "a receipt at a dangling link to the absent name {name}: (the refusal, the files the open staged)"
        );
        assert_eq!(
            (entries, absent),
            (0, Some(std::io::ErrorKind::NotFound)),
            "{name}: (the state directory's records, the lookup of the link's target)"
        );
        assert_eq!(still_link, Some(true), "{name}: the link is still a link");
    }
}

/// The state directory's path is re-pointed behind the owner lock: the locked directory moves aside and an empty
/// directory takes its path. A receipt that names a record of the locked directory is still refused: an existing
/// record keeps its bytes, and an absent reserved name gets no file.
#[test]
fn a_receipt_naming_a_record_of_the_locked_directory_is_refused_behind_a_re_pointed_state_path() {
    let state = state("receipt-re-pointed");
    fs::write(state.join("authority"), b"the authority record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let aside = state.with_extension("aside");
    fs::rename(&state, &aside).unwrap();
    fs::create_dir(&state).unwrap();

    let existing = open_receipt(&aside.join("authority"), &lock).err();
    let absent = open_receipt(&aside.join("assignment"), &lock).err();

    let kept = fs::read(aside.join("authority")).unwrap();
    let created = lookup(&aside.join("assignment"));
    drop(lock);
    fs::remove_dir(&state).unwrap();
    fs::rename(&aside, &state).unwrap();
    let _ = fs::remove_file(state.join("assignment"));
    remove(&state);
    let names = |record: &str| Some(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
    assert_eq!(existing, names("authority"));
    assert_eq!(kept, b"the authority record");
    assert_eq!(absent, names("assignment"));
    assert_eq!(created, Some(std::io::ErrorKind::NotFound));
}

/// The state directory's path is re-pointed behind the owner lock at a stand-in that holds records of its own, as
/// a directory at the path and as a link to it. A receipt addressed through the path names a record of the
/// stand-in, which the held directory's guards do not list. The soak refuses it ahead of the truncation and the
/// create: the stand-in's records keep their bytes, an absent reserved name gets no file, and a receipt outside
/// the state directory keeps its bytes too. With the path stable, that receipt opens.
#[test]
fn a_receipt_addressed_through_a_re_pointed_state_path_is_refused_and_the_stand_in_keeps_its_records()
 {
    use std::os::unix::fs::DirBuilderExt;
    for row in ["a stand-in directory", "a link to a stand-in"] {
        let state = state("receipt-stand-in");
        fs::write(state.join("authority"), b"the locked record").unwrap();
        let lock = OwnerLock::acquire(&state).unwrap();
        let outside = state.with_extension("receipt");
        let stable = open_receipt(&outside, &lock).map(drop);
        fs::write(&outside, b"a receipt outside").unwrap();
        let (aside, stand_in) = (
            state.with_extension("aside"),
            state.with_extension("stand-in"),
        );
        fs::DirBuilder::new().mode(0o700).create(&stand_in).unwrap();
        fs::write(stand_in.join("authority"), b"the stand-in's record").unwrap();
        fs::write(stand_in.join("mappings"), b"the stand-in's mappings").unwrap();
        fs::rename(&state, &aside).unwrap();
        if row == "a link to a stand-in" {
            std::os::unix::fs::symlink(&stand_in, &state).unwrap();
        } else {
            fs::rename(&stand_in, &state).unwrap();
        }

        let (refused, stages) = staging(|| {
            ["authority", "mappings", "assignment"]
                .map(|name| open_receipt(&state.join(name), &lock).err())
        });
        let beside = open_receipt(&outside, &lock).err();

        let kept = ["authority", "mappings"].map(|name| fs::read(state.join(name)).unwrap());
        let created = lookup(&state.join("assignment"));
        let (locked, receipt) = (
            fs::read(aside.join("authority")).unwrap(),
            fs::read(&outside).unwrap(),
        );
        drop(lock);
        if row == "a link to a stand-in" {
            fs::remove_file(&state).unwrap();
            fs::remove_dir_all(&stand_in).unwrap();
        } else {
            fs::remove_dir_all(&state).unwrap();
        }
        fs::rename(&aside, &state).unwrap();
        fs::remove_file(&outside).unwrap();
        remove(&state);
        let other = Some(
            "receipt: the state directory's path names another directory than the locked one"
                .to_owned(),
        );
        assert_eq!(stable, Ok(()), "{row}: the control, with the path stable");
        assert_eq!(
            refused,
            [other.clone(), other.clone(), other.clone()],
            "{row}"
        );
        assert_eq!(beside, other, "{row}");
        assert_eq!(
            kept,
            [
                b"the stand-in's record".to_vec(),
                b"the stand-in's mappings".to_vec()
            ],
            "{row}"
        );
        assert_eq!(created, Some(std::io::ErrorKind::NotFound), "{row}");
        assert_eq!(stages, 0, "{row}: no call staged a file");
        assert_eq!(locked, b"the locked record", "{row}");
        assert_eq!(receipt, b"a receipt outside", "{row}");
    }
}

/// `still_named` checks the final symlink itself, while `fs::metadata(&state)` follows the link and reaches the
/// locked directory.
#[test]
fn a_link_at_the_state_path_to_the_locked_directory_refuses_the_receipt_and_keeps_its_bytes() {
    let state = state("receipt-final-link");
    let lock = OwnerLock::acquire(&state).unwrap();
    let outside = state.with_extension("receipt");
    let stable = open_receipt(&outside, &lock).map(drop);
    fs::write(&outside, b"a receipt outside").unwrap();
    let aside = state.with_extension("aside");
    fs::rename(&state, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &state).unwrap();
    let through = fs::metadata(&state).and_then(|named| lock.directory().is(&named));
    let refused = open_receipt(&outside, &lock).err();
    let kept = fs::read(&outside).unwrap();
    drop(lock);
    fs::remove_file(&state).unwrap();
    fs::rename(&aside, &state).unwrap();
    fs::remove_file(&outside).unwrap();
    remove(&state);
    assert_eq!(stable, Ok(()), "the control, with the path stable");
    assert_eq!(
        through.ok(),
        Some(true),
        "premise: the link's target is the locked directory"
    );
    assert_eq!(
        refused,
        Some(
            "receipt: the state directory's path names another directory than the locked one"
                .to_owned()
        ),
        "the check judged the link"
    );
    assert_eq!(kept, b"a receipt outside");
}

#[test]
fn a_receipt_whose_parent_was_opened_in_a_stand_in_is_refused_when_the_state_path_names_the_locked_directory_again()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-parent-stand-in");
    fs::write(state.join("authority"), b"the locked record").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let (aside, stand_in) = (
        state.with_extension("aside"),
        state.with_extension("stand-in"),
    );
    fs::DirBuilder::new().mode(0o700).create(&stand_in).unwrap();
    fs::write(stand_in.join("authority"), b"the stand-in's record").unwrap();
    let mut seen = Vec::new();
    for name in ["authority", "assignment"] {
        fs::rename(&state, &aside).unwrap();
        fs::rename(&stand_in, &state).unwrap();
        let (path, held, other) = (state.clone(), aside.clone(), stand_in.clone());
        BEHIND_PARENT.set(Some(Box::new(move || {
            fs::rename(&path, &other).unwrap();
            fs::rename(&held, &path).unwrap();
        })));
        let (refused, stages) = staging(|| open_receipt(&state.join(name), &lock).err());
        let restored = BEHIND_PARENT.take().is_none();
        seen.push((
            name,
            refused,
            (restored, stages),
            fs::read(stand_in.join("authority")).ok(),
            lookup(&stand_in.join("assignment")),
            fs::read(state.join("authority")).ok(),
        ));
    }
    drop(lock);
    fs::remove_dir_all(&stand_in).unwrap();
    remove(&state);
    let moved = Some(MOVED.to_owned());
    let kept = Some(b"the stand-in's record".to_vec());
    let locked = Some(b"the locked record".to_vec());
    let absent = Some(std::io::ErrorKind::NotFound);
    assert_eq!(
        seen,
        [
            (
                "authority",
                moved.clone(),
                (true, 0),
                kept.clone(),
                absent,
                locked.clone()
            ),
            ("assignment", moved, (true, 0), kept, absent, locked),
        ],
        "(name, refusal, (the path named the locked directory again, the files the open staged), the stand-in's record, the stand-in's absent name, the locked record)"
    );
}

/// Only creation requires the parent check. An existing receipt opens when its path reaches the opened file, even
/// if the parent was opened in a stand-in.
#[test]
fn an_existing_receipt_whose_parent_was_opened_in_a_stand_in_opens_where_its_path_reaches_the_opened_file()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-parent-stand-in-one-file");
    fs::write(state.join("receipt"), b"an earlier receipt").unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let (aside, stand_in) = (
        state.with_extension("aside"),
        state.with_extension("stand-in"),
    );
    fs::DirBuilder::new().mode(0o700).create(&stand_in).unwrap();
    fs::hard_link(state.join("receipt"), stand_in.join("receipt")).unwrap();
    fs::rename(&state, &aside).unwrap();
    fs::rename(&stand_in, &state).unwrap();
    let (path, held, other) = (state.clone(), aside.clone(), stand_in.clone());
    BEHIND_PARENT.set(Some(Box::new(move || {
        fs::rename(&path, &other).unwrap();
        fs::rename(&held, &path).unwrap();
    })));
    let opened = open_receipt(&state.join("receipt"), &lock).map(drop);
    let restored = BEHIND_PARENT.take().is_none();
    let kept = fs::read(state.join("receipt")).unwrap();
    drop(lock);
    fs::remove_dir_all(&stand_in).unwrap();
    remove(&state);
    assert!(
        restored,
        "premise: the path named the locked directory again behind the parent's open"
    );
    assert_eq!(opened, Ok(()));
    assert_eq!(
        kept, b"an earlier receipt",
        "the open leaves the one file's bytes to the first write"
    );
}

#[test]
fn a_receipt_addressed_through_a_retargeted_link_to_the_state_directory_is_refused() {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-link-retargeted");
    fs::write(state.join("authority"), b"the locked record").unwrap();
    let (link, stand_in) = (
        state.with_extension("link"),
        state.with_extension("stand-in"),
    );
    std::os::unix::fs::symlink(&state, &link).unwrap();
    let lock = crate::soak::bound::owner_lock(&link.join("mappings")).unwrap();
    let stable = open_receipt(&link.join("receipt"), &lock).map(drop);
    fs::DirBuilder::new().mode(0o700).create(&stand_in).unwrap();
    fs::write(stand_in.join("authority"), b"the stand-in's record").unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&stand_in, &link).unwrap();
    let (refused, stages) = staging(|| {
        ["authority", "assignment"].map(|name| open_receipt(&link.join(name), &lock).err())
    });
    let kept = fs::read(stand_in.join("authority")).ok();
    let created = lookup(&stand_in.join("assignment"));
    drop(lock);
    fs::remove_file(&link).unwrap();
    fs::remove_dir_all(&stand_in).unwrap();
    remove(&state);
    let other = Some(
        "receipt: the state directory's path names another directory than the locked one"
            .to_owned(),
    );
    assert_eq!(stable, Ok(()), "the control, with the link stable");
    assert_eq!(refused, [other.clone(), other]);
    assert_eq!(stages, 0, "no call staged a file");
    assert_eq!(kept, Some(b"the stand-in's record".to_vec()));
    assert_eq!(created, Some(std::io::ErrorKind::NotFound));
}

#[test]
fn a_fifo_receipt_whose_name_another_fifo_takes_behind_the_open_is_refused_by_the_opened_file_s_check()
 {
    let state = state("receipt-fifo-replaced");
    let (fifo, aside) = (
        state.with_extension("fifo"),
        state.with_extension("fifo-aside"),
    );
    make_fifo(&fifo);
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let (at, moved) = (fifo.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || {
        fs::rename(&at, &moved).unwrap();
        make_fifo(&at);
    })));
    let refused = open_receipt(&fifo, &lock).err();
    let replaced = BEHIND_OPEN.take().is_none();
    let kinds = [&fifo, &aside].map(|path| {
        fs::symlink_metadata(path)
            .map(|named| named.file_type().is_fifo())
            .ok()
    });
    drop(reader);
    drop(lock);
    fs::remove_file(&fifo).unwrap();
    fs::remove_file(&aside).unwrap();
    remove(&state);
    assert!(
        replaced,
        "premise: another FIFO took the name behind the open"
    );
    assert_eq!(
        refused,
        Some(MOVED.to_owned()),
        "the opened file's check refuses a path that reaches another FIFO"
    );
    assert_eq!(
        kinds,
        [Some(true); 2],
        "both FIFOs stand behind the refusal"
    );
}

#[test]
fn a_receipt_in_a_directory_the_user_cannot_read_is_refused_and_creates_no_file() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    if unsafe { libc::geteuid() } == 0 {
        let _written = writeln!(
            std::io::stderr(),
            "not run: root reads a directory of mode 0o300"
        );
        return;
    }
    let state = state("receipt-unreadable-parent");
    let lock = OwnerLock::acquire(&state).unwrap();
    let parent = state.with_extension("receipts");
    fs::DirBuilder::new().mode(0o300).create(&parent).unwrap();
    let receipt = parent.join("receipt");
    let refused = open_receipt(&receipt, &lock).err();
    drop(lock);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    let created = lookup(&receipt);
    fs::remove_dir_all(&parent).unwrap();
    remove(&state);
    let denied = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        refused,
        Some(format!(
            "{} cannot be created: its directory cannot be read: {denied}",
            receipt.display()
        ))
    );
    assert_eq!(created, Some(std::io::ErrorKind::NotFound));
}

#[test]
fn a_refused_receipt_s_text_carries_the_cause_of_its_refusal() {
    let state = state("receipt-causes");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(outside.join("directory")).unwrap();
    std::os::unix::fs::symlink("loop", outside.join("loop")).unwrap();
    let os = std::io::Error::from_raw_os_error;
    let shown = |path: &Path| path.display().to_string();
    let created =
        |path: &Path, cause: String| format!("{} cannot be created: {cause}", shown(path));
    let opened = |path: &Path, code: i32| format!("receipt: {}: {}", shown(path), os(code));
    let (absent, slash) = (outside.join("absent/receipt"), outside.join("receipt/"));
    let (directory, looped) = (outside.join("directory"), outside.join("loop"));
    let long = outside.join("r".repeat(256));
    let rows = [
        (
            "an empty path",
            std::path::PathBuf::new(),
            "KESTRIKE_SOAK_RECEIPT names no path".to_owned(),
        ),
        (
            "a directory that does not exist",
            absent.clone(),
            created(&absent, format!("its directory: {}", os(libc::ENOENT))),
        ),
        (
            "a path that ends in a slash",
            slash.clone(),
            created(&slash, "the path ends in no file name".to_owned()),
        ),
        (
            "a directory at the name",
            directory.clone(),
            opened(&directory, libc::EISDIR),
        ),
        (
            "a link to itself at the name",
            looped.clone(),
            opened(&looped, libc::ELOOP),
        ),
        (
            "a name of 256 bytes",
            long.clone(),
            opened(&long, libc::ENAMETOOLONG),
        ),
    ];
    let refused = rows.each_ref().map(|(_, path, _)| open(path, &state).err());
    let left = (fs::read_dir(&outside).unwrap().count(), records(&state));
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    for ((place, _, expected), refused) in rows.iter().zip(refused) {
        assert_eq!(refused.as_ref(), Some(expected), "{place}");
    }
    assert_eq!(
        left,
        (2, 0),
        "(the planted entries beside the refused names, the state directory's records)"
    );
}

fn make_fifo(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

/// `make_socket` creates a filesystem-only socket inode at `path`.
fn make_socket(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` keeps the NUL-terminated path valid throughout the call. `S_IFSOCK` permits `0` as the device
    // argument.
    assert_eq!(
        unsafe { libc::mknod(name.as_ptr(), libc::S_IFSOCK | 0o600, 0) },
        0
    );
}

fn no_reader(receipt: &Path, kind: &str) -> String {
    format!(
        "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket: {} is {kind}",
        receipt.display()
    )
}

/// A blocking write-only open of a FIFO with no reader waits until a reader opens it, and the soak holds the owner
/// lock across the receipt's open, so the child's deadline bounds how long that open may take.
#[test]
fn a_receipt_at_a_fifo_with_no_reader_or_a_socket_is_refused_inside_the_deadline() {
    in_child(
        "soak::receipt::tests::a_receipt_at_a_fifo_with_no_reader_or_a_socket_is_refused_inside_the_deadline",
        || {
            let state = state("receipt-no-reader");
            let (fifo, link, socket) =
                (state.join("fifo"), state.join("link"), state.join("socket"));
            make_fifo(&fifo);
            std::os::unix::fs::symlink(&fifo, &link).unwrap();
            // The descriptor path keeps the Unix socket pathname within Linux's 107-byte limit regardless of the
            // length of `state`.
            let held = fs::File::open(&state).unwrap();
            let bound = format!("/proc/self/fd/{}/socket", held.as_raw_fd());
            let listener = std::os::unix::net::UnixListener::bind(bound).unwrap();
            let refusals = [&fifo, &link, &socket].map(|receipt| open(receipt, &state).err());
            let kinds = [&fifo, &link, &socket].map(|entry| {
                let kind = fs::symlink_metadata(entry).unwrap().file_type();
                (kind.is_fifo(), kind.is_symlink(), kind.is_socket())
            });
            let entries = records(&state);
            drop((listener, held));
            remove(&state);
            assert_eq!(
                refusals,
                [
                    Some(no_reader(&fifo, "a FIFO with no reader")),
                    Some(no_reader(&link, "a FIFO with no reader")),
                    Some(no_reader(&socket, "a socket")),
                ]
            );
            assert_eq!(
                kinds,
                [
                    (true, false, false),
                    (false, true, false),
                    (false, false, true)
                ],
                "each entry keeps its kind"
            );
            assert_eq!(
                entries, 3,
                "the refused opens create no entry beside the lock"
            );
        },
    );
}

/// Where standard output is a stream socket, `/dev/stdout` names it through a link to the process's descriptor.
/// `journal` models that descriptor link. For `relative`, the refusal preserves the `./` component.
#[test]
fn the_refusal_of_a_fifo_with_no_reader_or_a_socket_names_the_receipt_s_path_and_the_kind_of_stream()
 {
    in_child(
        "soak::receipt::tests::the_refusal_of_a_fifo_with_no_reader_or_a_socket_names_the_receipt_s_path_and_the_kind_of_stream",
        || {
            let state = state("receipt-stream-text");
            let (fifo, journal) = (state.join("fifo"), state.join("journal"));
            let relative = state.join(".").join("journal");
            make_fifo(&fifo);
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let descriptor = format!("/proc/self/fd/{}", ours.as_raw_fd());
            std::os::unix::fs::symlink(&descriptor, &journal).unwrap();
            let kind = fs::metadata(&journal).map(|named| named.file_type().is_socket());
            let refusals = [&fifo, &journal, &relative].map(|receipt| open(receipt, &state).err());
            let entries = records(&state);
            drop((ours, theirs));
            remove(&state);
            assert_eq!(
                kind.map_err(|error| error.kind()),
                Ok(true),
                "premise: the link leads to a socket"
            );
            assert_eq!(
                refusals,
                [
                    Some(format!(
                        "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket: {} is a FIFO with no \
                         reader",
                        fifo.display()
                    )),
                    Some(format!(
                        "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket: {} is a socket",
                        journal.display()
                    )),
                    Some(format!(
                        "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket: {} is a socket",
                        relative.display()
                    )),
                ],
                "the refusal of (a FIFO with no reader, a link to a stream socket's descriptor, that link \
                 through another spelling of its path)"
            );
            assert_eq!(
                entries, 2,
                "the refused opens create no entry beside the FIFO and the link"
            );
        },
    );
}

#[test]
fn a_receipt_at_a_full_fifo_refuses_a_write_at_once_and_its_reader_takes_a_later_line() {
    in_child(
        "soak::receipt::tests::a_receipt_at_a_full_fifo_refuses_a_write_at_once_and_its_reader_takes_a_later_line",
        || {
            let state = state("receipt-fifo-reader");
            let fifo = state.join("fifo");
            make_fifo(&fifo);
            let mut reader = nonblocking(&fifo, fs::OpenOptions::new().read(true));
            let mut opened = open(&fifo, &state).unwrap();
            let mut filler = nonblocking(&fifo, fs::OpenOptions::new().write(true));
            let filled = filler.write(&[b'.'; 1 << 20]).unwrap();
            let refused = opened
                .write(b"a receipt line\n")
                .map_err(|error| error.kind());
            let mut fill = vec![0; filled];
            let drained = reader.read(&mut fill).unwrap();
            let written = opened.write_all(b"a receipt line\n").is_ok();
            let mut line = String::new();
            let read = std::io::BufReader::new(reader).read_line(&mut line);
            remove(&state);
            assert_eq!(refused, Err(io::ErrorKind::WouldBlock));
            assert_eq!(drained, filled, "premise: the reader empties the FIFO");
            assert!(written);
            assert_eq!(
                (read.ok(), line.as_str()),
                (Some(15), "a receipt line\n"),
                "the refused write left no byte ahead of the line"
            );
        },
    );
}

fn nonblocking(path: &Path, how: &mut fs::OpenOptions) -> File {
    how.custom_flags(libc::O_NONBLOCK).open(path).unwrap()
}

const FIRST: &str = "the first line\n";

fn partial_of(receipt: &Path) -> std::path::PathBuf {
    let mut name = receipt.as_os_str().to_owned();
    name.push(super::super::partial::PARTIAL_SUFFIX);
    name.into()
}

fn receipt(path: &Path, patience: Duration) -> Receipt {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    Receipt::over(file, None, FIRST.to_owned(), patience)
}

fn put(receipt: &mut Receipt, bytes: &[u8]) -> io::Result<()> {
    receipt.write_all(bytes)?;
    loop {
        match receipt.flush() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => std::thread::yield_now(),
            flushed => return flushed,
        }
    }
}

#[test]
fn a_receipt_keeps_an_earlier_receipt_until_its_first_record_and_opens_with_its_first_line() {
    let state = state("receipt-first-record");
    let path = state.join("receipt");
    let earlier = b"an earlier receipt, longer than both lines of the next one";
    fs::write(&path, earlier).unwrap();
    drop(receipt(&path, Duration::from_secs(20)));
    let undriven = fs::read(&path).unwrap();
    let mut file = receipt(&path, Duration::from_secs(20));
    file.flush().unwrap();
    let flushed = fs::read(&path).unwrap();
    file.write_all(b"record ").unwrap();
    let open = file.flush().map_err(|error| error.kind());
    let held = fs::read(&path).unwrap();
    let first = put(&mut file, b"1\n").map(|()| fs::read_to_string(&path).unwrap());
    let split = put(&mut file, b"record 2\nrecord 3\nrec").map_err(|error| error.kind());
    let whole = fs::read_to_string(&path).unwrap();
    put(&mut file, b"ord 4\n").unwrap();
    let ended = fs::read_to_string(&path).unwrap();
    remove(&state);
    assert_eq!(undriven, earlier, "a receipt with no record");
    assert_eq!(flushed, earlier, "a flush with no record");
    assert_eq!(
        (open, held.as_slice()),
        (Err(io::ErrorKind::InvalidInput), &earlier[..]),
        "a flush of a line with no line feed is refused and writes nothing"
    );
    assert_eq!(first.unwrap(), "the first line\nrecord 1\n");
    assert_eq!(split, Err(io::ErrorKind::InvalidInput));
    assert!(
        whole.starts_with("the first line\nrecord 1\nrecord 2\n") && !whole.contains("rec\n"),
        "{whole}"
    );
    assert_eq!(
        ended,
        "the first line\nrecord 1\nrecord 2\nrecord 3\nrecord 4\n"
    );
}

#[test]
fn a_line_past_the_receipt_s_limit_ends_the_receipt_and_leaves_an_earlier_one_whole() {
    let state = state("receipt-line-limit");
    let path = state.join("receipt");
    fs::write(&path, b"an earlier receipt").unwrap();
    let longest = format!("{}\n", "x".repeat(LINE_LIMIT - 1));
    let mut long = receipt(&path, Duration::from_secs(20));
    let parts = [&b"x"[..], longest.as_bytes()].map(|part| {
        let written = long.write_all(part);
        written.map_err(|error| (error.kind(), error.to_string()))
    });
    let behind = put(&mut long, b"record 2\n").map_err(|error| error.to_string());
    drop(long);
    let kept = fs::read(&path).unwrap();
    let mut whole = receipt(&path, Duration::from_secs(20));
    let fits = put(&mut whole, longest.as_bytes()).is_ok();
    let written = fs::read_to_string(&path).unwrap();
    remove(&state);
    let refused = (
        io::ErrorKind::InvalidData,
        "a line of the receipt passes 4096 bytes".to_owned(),
    );
    assert_eq!(parts, [Ok(()), Err(refused)]);
    assert_eq!(
        behind,
        Err("an earlier line of the receipt was not written whole".to_owned())
    );
    assert_eq!(kept, b"an earlier receipt");
    assert!(fits, "a line of the limit's length with its line feed");
    assert_eq!(written, format!("{FIRST}{longest}"));
}

pub(in crate::soak) struct Gated {
    pub(in crate::soak) release: std::sync::mpsc::Sender<()>,
    pub(in crate::soak) reached: std::sync::mpsc::Receiver<()>,
}

impl Gated {
    pub(in crate::soak) fn at(stalled: Attempt) -> Self {
        let (release, gate) = std::sync::mpsc::channel();
        let (reaches, reached) = std::sync::mpsc::channel();
        AT_ATTEMPT.set(Some(Box::new(move |attempt| {
            if attempt == stalled && reaches.send(()).is_ok() {
                let _ = gate.recv_timeout(Duration::from_secs(20));
            }
            Ok(())
        })));
        Self { release, reached }
    }
}

fn a_run_behind_a_stalled_one(name: &str, attempt: Attempt) {
    use super::super::inputs::{Given, InForce};
    let state = state(name);
    let path = state.join("receipt");
    fs::write(&path, b"an earlier receipt").unwrap();
    let open = |lock: &OwnerLock, seed| {
        let given = |value| Given { value, given: true };
        let taken = InForce::soak(
            None,
            given(60),
            given(seed),
            Given {
                value: false,
                given: true,
            },
            |_| None,
        );
        Locked::under(lock).open_receipt(&path, &taken)
    };
    let opened = |lock: &OwnerLock, seed| open(lock, seed).unwrap();
    let aside = state.join("the-first-run");
    let lock = Held::acquire(&state).unwrap();
    let gate = Gated::at(attempt);
    let mut stalled = opened(&lock, 1);
    stalled.patience = Duration::from_millis(200);
    let begun = Instant::now();
    let cut = put(&mut stalled, b"the first run\n").map_err(|error| error.kind());
    let waited = begun.elapsed();
    let reached = gate.reached.recv_timeout(Duration::from_secs(20));
    reached.expect("premise: the output thread reaches the gate");
    let dropping = Instant::now();
    drop(stalled);
    drop(lock);
    let dropped = dropping.elapsed();
    let next = |lock: OwnerLock| {
        let refused = open(&lock, 2).err();
        fs::rename(partial_of(&path), &aside).unwrap();
        let mut second = opened(&lock, 2);
        put(&mut second, b"the second run\n").unwrap();
        (lock, second, refused)
    };
    let early = OwnerLock::acquire(&state).map_err(|error| error.kind());
    let excluded = early.as_ref().err().copied();
    let mut second = early.ok().map(next);
    drop(gate.release);
    let waiting = Instant::now();
    while second.is_none() {
        assert!(
            waiting.elapsed() < Duration::from_secs(20),
            "the lock stays taken"
        );
        std::thread::yield_now();
        second = OwnerLock::acquire(&state).ok().map(next);
    }
    super::super::acceptance_tests::until("the output threads never ended", || {
        super::super::output::WRITERS.unfinished() == 0
    });
    let (lock, mut second, refused) = second.unwrap();
    put(&mut second, b"its last line\n").unwrap();
    let written = fs::read_to_string(partial_of(&path)).unwrap();
    let stood = fs::read(&path).unwrap();
    let first = fs::read_to_string(&aside).unwrap();
    drop((second, lock));
    remove(&state);
    assert_eq!(stood, b"an earlier receipt", "the receipt's own file");
    assert_eq!(
        refused,
        Some(format!(
            "receipt: {}.partial exists and keeps what it holds: a run that was killed, that parked or whose \
             receipt was not published leaves its lines in a file of that name. Read the entry and that \
             run's printed lines ahead of any run on its volume. Where that run was killed or parked, ended \
             on an error, or its act keeps the volume, start no run and escalate with the entry. Where its \
             act was a rerun, or the entry is no run's, move the entry to another name, which keeps what it \
             holds, and run again",
            path.display()
        )),
        "the next run's open while the first run's partial file stands"
    );
    assert_eq!(
        (first.ends_with("the first run\n"), first.is_empty()),
        (attempt == Attempt::Part, attempt == Attempt::Emptying),
        "the first run's partial file, moved aside: {first}"
    );
    assert_eq!(cut, Err(io::ErrorKind::TimedOut));
    assert!(waited < Duration::from_secs(10), "{waited:?}");
    assert!(
        dropped < Duration::from_secs(10),
        "the end waits for no write: {dropped:?}"
    );
    let (inputs, lines) = written.split_once('\n').unwrap();
    assert!(
        inputs.contains("\"KESTRIKE_SOAK_SEED\": {\"value\": 2,"),
        "the second run's inputs open its receipt: {written}"
    );
    assert_eq!(lines, "the second run\nits last line\n", "{written}");
    assert_eq!(
        excluded,
        Some(io::ErrorKind::WouldBlock),
        "the stalled write keeps the owner lock"
    );
}

#[test]
fn a_write_past_its_time_keeps_the_owner_lock_until_it_ends_and_no_byte_of_it_reaches_the_next_run()
{
    in_child(
        "soak::receipt::tests::a_write_past_its_time_keeps_the_owner_lock_until_it_ends_and_no_byte_of_it_reaches_the_next_run",
        || a_run_behind_a_stalled_one("receipt-write-behind-lock", Attempt::Part),
    );
}

#[test]
fn a_truncation_past_its_time_ends_the_first_record_and_cuts_no_byte_of_the_next_run() {
    in_child(
        "soak::receipt::tests::a_truncation_past_its_time_ends_the_first_record_and_cuts_no_byte_of_the_next_run",
        || a_run_behind_a_stalled_one("receipt-truncation-behind-lock", Attempt::Emptying),
    );
}

#[test]
fn a_receipt_opened_for_a_run_s_inputs_holds_them_whole_ahead_of_its_first_record() {
    use super::super::inputs::{Given, InForce};
    const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
    let state = state("receipt-run-inputs");
    let path = state.join("receipt");
    fs::write(&path, b"an earlier receipt").unwrap();
    let lock = Held::acquire(&state).unwrap();
    let seconds = Given {
        value: 60,
        given: false,
    };
    let seed = Given {
        value: 9,
        given: true,
    };
    let switch = Given {
        value: true,
        given: true,
    };
    let bound = |name: &'static str| (name == "KESTRIKE_N_REG").then(|| "3".to_owned());
    let taken = InForce::soak(Some(REVISION), seconds, seed, switch, bound);
    let mut file = Locked::under(&lock).open_receipt(&path, &taken).unwrap();
    let opened = fs::read(&path).unwrap();
    put(&mut file, b"record 1\n").unwrap();
    drop(file);
    let written = fs::read_to_string(partial_of(&path)).unwrap();
    let stood = fs::read(&path).unwrap();
    drop(lock);
    remove(&state);
    assert_eq!(opened, b"an earlier receipt");
    assert_eq!(stood, b"an earlier receipt", "behind the first record");
    assert_eq!(
        written,
        "{\"envelope\": {\"version\": 1, \"section\": \"inputs\"}, \"inputs\": {\"mode\": \"soak\", \
         \"revision\": \"0123456789abcdef0123456789abcdef01234567\", \
         \"KESTRIKE_SOAK_SECONDS\": {\"value\": 60, \"given\": false}, \
         \"KESTRIKE_SOAK_SEED\": {\"value\": 9, \"given\": true}, \
         \"KESTRIKE_ALLOW_NO_IOMMU\": {\"value\": true, \"given\": true}, \
         \"KESTRIKE_N_REG\": {\"value\": 3, \"given\": true}}}\nrecord 1\n"
    );
}

#[test]
fn a_record_that_outlasts_its_bound_ends_a_receipt_that_took_its_first_line() {
    let state = state("receipt-record-stalled");
    let fifo = state.join("fifo");
    make_fifo(&fifo);
    let mut reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let mut file = receipt(&fifo, Duration::from_millis(200));
    put(&mut file, b"record 1\n").unwrap();
    let line = format!("{}\n", "x".repeat(LINE_LIMIT - 1));
    let cut = (0..1 << 12).find_map(|_| put(&mut file, line.as_bytes()).err());
    let mut held = vec![0; 1 << 25];
    let mut read = 0;
    while let Ok(more @ 1..) = reader.read(&mut held[read..]) {
        read += more;
    }
    let behind = put(&mut file, b"record 3\n").map_err(|error| error.to_string());
    let rest = reader.read(&mut held[read..]).unwrap_or(0);
    remove(&state);
    assert_eq!(
        cut.map(|error| error.kind()),
        Some(std::io::ErrorKind::TimedOut)
    );
    assert!(held.starts_with(b"the first line\nrecord 1\nxxx"));
    assert_eq!(
        behind,
        Err("an earlier line of the receipt was not written whole".to_owned())
    );
    assert_eq!(rest, 0, "no later record stands behind the partial one");
}

#[test]
fn a_receipt_whose_first_line_is_refused_or_outlasts_its_bound_takes_no_record() {
    let state = state("receipt-first-line-refused");
    let fifo = state.join("fifo");
    make_fifo(&fifo);
    let mut reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let mut filler = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    while filler.write(&[b'.'; 4096]).is_ok() {}
    let patience = Duration::from_millis(200);
    let mut stalled = receipt(&fifo, patience);
    let begun = Instant::now();
    let first = put(&mut stalled, b"record 1\n").map_err(|error| error.kind());
    let waited = begun.elapsed();
    let mut held = vec![0; 1 << 20];
    let read = reader.read(&mut held).unwrap();
    let second = put(&mut stalled, b"record 2\n").map_err(|error| error.to_string());
    let rest = reader.read(&mut held[read..]).unwrap_or(0);
    let mut full = receipt(Path::new("/dev/full"), Duration::from_secs(20));
    let refused = put(&mut full, b"record 1\n").map_err(|error| error.raw_os_error());
    let behind = put(&mut full, b"record 2\n").map_err(|error| error.to_string());
    remove(&state);
    assert_eq!(first, Err(std::io::ErrorKind::TimedOut));
    assert!(
        waited >= patience && waited < Duration::from_secs(20),
        "{waited:?}"
    );
    assert!(held[..read + rest].iter().all(|&byte| byte == b'.'));
    assert_eq!(refused, Err(Some(libc::ENOSPC)));
    let ended = Err("an earlier line of the receipt was not written whole".to_owned());
    assert_eq!((second, behind), (ended.clone(), ended));
}

#[test]
fn a_receipt_another_run_still_writes_is_refused_to_a_run_on_another_state_directory() {
    use super::super::inputs::{Given, InForce};
    let states = ["receipt-held-first", "receipt-held-second"].map(state);
    let path = states[0].with_extension("receipt");
    let link = states[1].with_extension("link");
    fs::write(&path, b"an earlier receipt").unwrap();
    fs::hard_link(&path, &link).unwrap();
    let given = |value| Given { value, given: true };
    let taken = InForce::soak(
        None,
        given(60),
        given(1),
        Given {
            value: false,
            given: true,
        },
        |_| None,
    );
    let locks = [0, 1].map(|at| Held::acquire(&states[at]).unwrap());
    let gate = Gated::at(Attempt::Part);
    let mut stalled = Locked::under(&locks[0])
        .open_receipt(&path, &taken)
        .unwrap();
    stalled.patience = Duration::from_millis(200);
    let cut = put(&mut stalled, b"the first run\n").map_err(|error| error.kind());
    drop(stalled);
    let next = || Locked::under(&locks[1]).open_receipt(&link, &taken);
    let refused = next().err();
    drop(gate.release);
    let waiting = Instant::now();
    let mut second = next();
    while second.is_err() && waiting.elapsed() < Duration::from_secs(5) {
        std::thread::yield_now();
        second = next();
    }
    let written = second.and_then(|mut second| {
        put(&mut second, b"the second run\n").map_err(|error| error.to_string())?;
        fs::read_to_string(partial_of(&link)).map_err(|error| error.to_string())
    });
    let stood = fs::read(&path).unwrap();
    drop(locks);
    super::super::acceptance_tests::until("the output threads never ended", || {
        super::super::output::WRITERS.unfinished() == 0
    });
    for partial in [partial_of(&path), partial_of(&link)] {
        fs::remove_file(partial).unwrap();
    }
    fs::remove_file(&path).unwrap();
    fs::remove_file(&link).unwrap();
    for state in &states {
        remove(state);
    }
    assert_eq!(stood, b"an earlier receipt", "the file both names lead to");
    assert_eq!(cut, Err(io::ErrorKind::TimedOut));
    assert_eq!(
        refused,
        Some(format!(
            "receipt: {}: another run holds this receipt",
            link.display()
        ))
    );
    let written = written.unwrap();
    assert!(written.ends_with("}}\nthe second run\n"), "{written}");
    assert!(!written.contains("the first run"), "{written}");
}

#[test]
fn a_look_at_the_receipt_s_kind_that_outlasts_the_deadline_leaves_an_earlier_receipt_whole() {
    let state = state("receipt-late-kind");
    let path = state.join("receipt");
    fs::write(&path, b"an earlier receipt").unwrap();
    let gate = Gated::at(Attempt::Kind);
    let mut late = receipt(&path, Duration::from_millis(200));
    let first = put(&mut late, b"record 1\n").map_err(|error| error.kind());
    drop(gate.release);
    super::super::acceptance_tests::until("the output thread never ended", || {
        gate.reached.recv_timeout(Duration::ZERO)
            == Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    });
    let kept = fs::read(&path).unwrap();
    remove(&state);
    assert_eq!(first, Err(io::ErrorKind::TimedOut));
    assert_eq!(kept, b"an earlier receipt");
}

#[test]
fn a_receipt_s_truncation_its_first_line_and_its_first_record_share_one_deadline() {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let state = state("receipt-one-deadline");
    let path = state.join("receipt");
    let mut held = Vec::new();
    let judged = [1, 2, 4, 8].into_iter().find_map(|scale| {
        fs::write(&path, b"an earlier receipt").unwrap();
        let stall = Duration::from_millis(600) * scale;
        let deadline = Duration::from_secs(1) * scale;
        let (stalled, stalls) = channel();
        AT_ATTEMPT.set(Some(Box::new(move |attempt| {
            if attempt != Attempt::Kind {
                std::thread::sleep(stall);
                let _ = stalled.send(attempt);
            }
            Ok(())
        })));
        let mut slow = receipt(&path, deadline);
        let begun = Instant::now();
        let first = put(&mut slow, b"record 1\n").map_err(|error| error.kind());
        let waited = begun.elapsed();
        drop(slow);
        let mut acts = Vec::new();
        let ended = loop {
            match stalls.recv_timeout(Duration::from_secs(20) + stall) {
                Ok(act) => acts.push(act),
                Err(ended) => break ended,
            }
        };
        assert_eq!(
            ended,
            RecvTimeoutError::Disconnected,
            "the output thread never ended"
        );
        let left = fs::read(&path).unwrap();
        if acts == [Attempt::Emptying, Attempt::Part] {
            return Some((first, waited, deadline, left));
        }
        held.push((deadline, acts, first, waited));
        None
    });
    remove(&state);
    let Some((first, waited, deadline, left)) = judged else {
        panic!("premise: at no deadline did the write begin ahead of it: {held:?}");
    };
    assert_eq!(first, Err(io::ErrorKind::TimedOut), "{deadline:?}");
    assert_eq!(
        left, b"the first line\nrecord 1\n",
        "{deadline:?}: the write that began ahead of the deadline lands whole behind it"
    );
    assert!(waited < deadline * 10, "{deadline:?}: {waited:?}");
}

#[test]
fn a_first_write_whose_emptying_is_refused_once_empties_the_receipt_on_its_retry() {
    use super::super::output::delivered;
    let state = state("receipt-emptying-retried");
    let path = state.join("receipt");
    let mut seen = Vec::new();
    for (step, refusal) in [Attempt::Kind, Attempt::Emptying]
        .into_iter()
        .flat_map(|step| [(step, libc::EINTR), (step, libc::EAGAIN)])
    {
        fs::write(
            &path,
            b"an earlier receipt, longer than the next one's line",
        )
        .unwrap();
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let (count, refusals) = std::sync::mpsc::channel();
        let mut left = Some(refusal);
        AT_ATTEMPT.set(Some(Box::new(move |attempt| {
            match left.take_if(|_| attempt == step) {
                Some(code) => {
                    count.send(code).unwrap();
                    Err(io::Error::from_raw_os_error(code))
                }
                None => Ok(()),
            }
        })));
        let mut output = Descriptor::emptying(file, None);
        let until = Instant::now() + Duration::from_secs(20);
        let written = delivered(&mut output, b"a line\n", until).map_err(|error| error.kind());
        let refused = refusals.try_iter().eq([refusal]);
        seen.push((refusal, refused, written, fs::read(&path).unwrap()));
    }
    remove(&state);
    for (refusal, refused, written, left) in seen {
        assert!(refused, "premise: the first attempt met errno {refusal}");
        assert_eq!(written, Ok(true), "errno {refusal}");
        assert_eq!(
            left, b"a line\n",
            "errno {refusal}: no byte of the earlier receipt stands behind the line"
        );
    }
}

fn write_only(path: &Path) -> Result<(), Option<i32>> {
    (fs::OpenOptions::new().write(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map(drop)
        .map_err(|error| error.raw_os_error())
}

/// A process with no controlling terminal fails a write-only `O_NONBLOCK` open of `/dev/tty` with `ENXIO`.
#[test]
fn a_receipt_at_a_character_device_that_fails_with_enxio_is_refused_with_the_open_s_error() {
    in_child(
        "soak::receipt::tests::a_receipt_at_a_character_device_that_fails_with_enxio_is_refused_with_the_open_s_error",
        || {
            // SAFETY: `setsid` takes no arguments; this child leads no process group, so it starts a session.
            let session = unsafe { libc::setsid() };
            assert_ne!(session, -1, "the child starts a session without a terminal");
            let pinned = match (fs::OpenOptions::new().read(true))
                .custom_flags(libc::O_PATH)
                .open("/dev/tty")
            {
                Ok(pinned) => pinned,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let _written = writeln!(std::io::stderr(), "not run: the host has no /dev/tty");
                    return;
                }
                Err(error) => panic!("the premise: /dev/tty opens with O_PATH: {error}"),
            };
            let device = pinned.metadata().unwrap().file_type().is_char_device();
            assert!(device, "the premise: /dev/tty is a character device");
            // The link names the pinned device through its descriptor, so the receipt's opens reach that device
            // whatever stands at `/dev/tty` later.
            let tty = std::path::PathBuf::from(format!("/proc/self/fd/{}", pinned.as_raw_fd()));
            assert_eq!(
                write_only(&tty),
                Err(Some(libc::ENXIO)),
                "the premise: /dev/tty fails ENXIO"
            );
            let state = state("receipt-no-terminal");
            let receipt = state.join("tty");
            std::os::unix::fs::symlink(&tty, &receipt).unwrap();
            let linked = write_only(&receipt);
            let refusal = (linked == Err(Some(libc::ENXIO))).then(|| open(&receipt, &state).err());
            remove(&state);
            drop(pinned);
            assert_eq!(
                linked,
                Err(Some(libc::ENXIO)),
                "the premise: the link to /dev/tty fails ENXIO"
            );
            let refused = std::io::Error::from_raw_os_error(libc::ENXIO);
            assert_eq!(
                refusal,
                Some(Some(format!("receipt: {}: {refused}", receipt.display())))
            );
        },
    );
}

/// A write-only open of a file under a read lease waits for the lease break, for up to the kernel's
/// `lease-break-time`. With `O_NONBLOCK`, the open fails with `EWOULDBLOCK`.
#[test]
fn a_receipt_at_a_file_under_a_lease_is_refused_with_the_lease_error_and_keeps_its_bytes() {
    in_child(
        "soak::receipt::tests::a_receipt_at_a_file_under_a_lease_is_refused_with_the_lease_error_and_keeps_its_bytes",
        || {
            let state = state("receipt-leased");
            let receipt = state.join("receipt");
            let mut seeded = (fs::OpenOptions::new().write(true))
                .create_new(true)
                .open(&receipt)
                .unwrap();
            seeded.write_all(b"a leased receipt").unwrap();
            drop(seeded);
            let leased = fs::File::open(&receipt).unwrap();
            let granted = crate::lease::granted(&leased, libc::F_RDLCK);
            if !matches!(granted, Ok(true)) {
                drop(leased);
                remove(&state);
                assert!(
                    granted.is_ok(),
                    "the premise: the child takes a read lease: {granted:?}"
                );
                let _written = writeln!(
                    std::io::stderr(),
                    "not run: the file system grants no read lease"
                );
                return;
            }
            let refusal = open(&receipt, &state).err();
            let kept = fs::read(&receipt).unwrap();
            drop(leased);
            remove(&state);
            let busy = std::io::Error::from_raw_os_error(libc::EWOULDBLOCK);
            assert_eq!(
                refusal,
                Some(format!("receipt: {}: {busy}", receipt.display()))
            );
            assert_eq!(
                kept, b"a leased receipt",
                "the refused open truncates nothing"
            );
        },
    );
}

#[test]
fn an_existing_regular_receipt_opens_write_only_and_keeps_its_bytes_until_the_first_write_empties_it()
 {
    const PREVIOUS: &[u8] = b"the previous run's receipt lines";
    let state = state("receipt-regular");
    let receipt = state.join("receipt");
    let link = state.join("link");
    std::os::unix::fs::symlink(&receipt, &link).unwrap();
    let seen = [&receipt, &link].map(|named| {
        fs::write(&receipt, PREVIOUS).unwrap();
        let opened = open(named, &state).map(|file| {
            // SAFETY: `file` owns its descriptor for the call; `F_GETFL` reads its status flags.
            let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
            let lock = file.try_clone().unwrap();
            let mut file = Receipt::over(file, None, String::new(), Duration::from_secs(20));
            let behind_open = fs::read(&receipt).ok();
            let empty = file.write(b"").map_err(|error| error.kind());
            let behind_empty = fs::read(&receipt).ok();
            let first = put(&mut file, b"a line\n").is_ok();
            let behind_first = fs::read(&receipt).ok();
            let second = put(&mut file, b"another\n").is_ok();
            // The writer reports a write before it closes its descriptor, and a forked child can hold a copy for longer.
            // The unlock releases the lock for every copy, so the next open can take it.
            lock.unlock().unwrap();
            (
                flags,
                (behind_open, empty, behind_empty),
                (first, behind_first, second),
            )
        });
        (opened, fs::read(&receipt).ok())
    });
    remove(&state);
    for (opened, left) in seen {
        let (flags, kept, written) = opened.unwrap();
        assert!(flags >= 0, "F_GETFL reads the receipt's flags");
        assert_eq!(
            flags & libc::O_ACCMODE,
            libc::O_WRONLY,
            "the receipt opens write-only"
        );
        assert_eq!(
            kept,
            (Some(PREVIOUS.to_vec()), Ok(0), Some(PREVIOUS.to_vec())),
            "(the receipt's bytes behind the open, a write of no bytes, the receipt's bytes behind that write)"
        );
        assert_eq!(
            written,
            (true, Some(b"a line\n".to_vec()), true),
            "(the first line is written, the receipt holds that line alone, the second line is written)"
        );
        assert_eq!(
            left,
            Some(b"a line\nanother\n".to_vec()),
            "the second write follows the first line"
        );
    }
}

/// While a descriptor holds an unlinked regular file, `canonicalize` returns `NotFound` for its `/proc/self/fd`
/// path. `open` reopens the same file through that path and through a symbolic link to it.
#[test]
fn a_receipt_at_an_unlinked_regular_file_opens_through_its_descriptor_path_and_is_emptied_by_its_first_write()
 {
    in_child(
        "soak::receipt::tests::a_receipt_at_an_unlinked_regular_file_opens_through_its_descriptor_path_and_is_emptied_by_its_first_write",
        || {
            let state = state("receipt-unlinked");
            let named = state.join("sink");
            fs::write(&named, b"").unwrap();
            let held = fs::File::open(&named).unwrap();
            fs::remove_file(&named).unwrap();
            let through = std::path::PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
            let link = state.join("link");
            std::os::unix::fs::symlink(&through, &link).unwrap();
            let own = held.metadata().unwrap();
            let unresolved = fs::canonicalize(&through).err().map(|error| error.kind());
            let seen = [&through, &link].map(|receipt| {
                fs::write(&through, b"the previous run's receipt lines").unwrap();
                let opened = open(receipt, &state).map(|file| {
                    let opened = file.metadata().ok();
                    let opened = opened.map(|opened| (opened.dev(), opened.ino(), opened.len()));
                    let mut file =
                        Receipt::over(file, None, String::new(), Duration::from_secs(20));
                    (opened, put(&mut file, b"a line\n").is_ok())
                });
                super::super::acceptance_tests::until("the output thread never ended", || {
                    super::super::output::WRITERS.unfinished() == 0
                });
                (opened, fs::read(&through).ok())
            });
            drop(held);
            remove(&state);
            assert_eq!(own.nlink(), 0, "premise: the file's link count is zero");
            assert_eq!(
                unresolved,
                Some(std::io::ErrorKind::NotFound),
                "premise: `canonicalize` fails at the descriptor path"
            );
            for (opened, kept) in seen {
                assert_eq!(
                    opened,
                    Ok((Some((own.dev(), own.ino(), 32)), true)),
                    "the open returns the held file with its 32 bytes, and the line is written"
                );
                assert_eq!(
                    kept,
                    Some(b"a line\n".to_vec()),
                    "the first write empties the file ahead of its line"
                );
            }
        },
    );
}

#[test]
fn a_receipt_at_a_fifo_the_user_cannot_write_is_refused_with_the_open_s_error() {
    use std::os::unix::fs::PermissionsExt;
    let state = state("receipt-unwritable-fifo");
    let fifo = state.join("fifo");
    make_fifo(&fifo);
    fs::set_permissions(&fifo, fs::Permissions::from_mode(0o400)).unwrap();
    let direct = write_only(&fifo);
    let refusal = (direct == Err(Some(libc::EACCES))).then(|| open(&fifo, &state).err());
    remove(&state);
    // A caller with effective `CAP_DAC_OVERRIDE` bypasses the FIFO's mode 0o400 write restriction.
    if direct == Err(Some(libc::ENXIO)) {
        let _written = writeln!(
            std::io::stderr(),
            "not run: the caller passes the write check of a FIFO of mode 0o400"
        );
        return;
    }
    assert_eq!(
        direct,
        Err(Some(libc::EACCES)),
        "the premise: the FIFO refuses a write-only open"
    );
    let refused = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        refusal,
        Some(Some(format!("receipt: {}: {refused}", fifo.display())))
    );
}

#[test]
fn stream_names_no_kind_where_its_lookup_fails() {
    let state = state("receipt-kind-lookup");
    let (absent, dangling) = (state.join("absent"), state.join("dangling"));
    std::os::unix::fs::symlink(&absent, &dangling).unwrap();
    let (fifo, linked) = (state.join("fifo"), state.join("linked"));
    make_fifo(&fifo);
    std::os::unix::fs::symlink(&fifo, &linked).unwrap();
    let answers = [&absent, &dangling, &linked].map(|named| {
        let entry = Entry::of(named);
        entry.map(|entry| entry.stream()).ok()
    });
    remove(&state);
    assert_eq!(
        answers,
        [Some(None), Some(None), Some(Some("a FIFO with no reader"))],
        "a link to a FIFO answers by its target, so the dangling link answers by its failed lookup"
    );
}

/// For pipe input, `noted` returns `Err(UnexpectedEof)` when the pipe is empty and all writers have closed.
fn noted(notes: &mut impl Read) -> Result<char, std::io::ErrorKind> {
    let mut note = [0];
    notes.read_exact(&mut note).map_err(|error| error.kind())?;
    Ok(char::from(note[0]))
}

/// While [`open`] holds the owner lock, its hook starts a thread that waits for the quiet guard and then spawns a
/// child. The child stops at a `pre_exec` hook, after its fork and before its `execve`, and the case then takes
/// the same owner lock again. The pipe carries `w` each time the thread's wait finds a membership live and `c`
/// from the child at its hook. Reading `w` under the owner lock confirms that the spawning thread observed a live
/// membership. If the child forks while `open` holds the lock, it inherits the lock descriptor, so the second
/// acquisition returns `WouldBlock`.
#[test]
fn a_child_spawned_beside_an_open_is_cloned_behind_it_and_holds_no_copy_of_the_owner_lock() {
    in_child(
        "soak::receipt::tests::a_child_spawned_beside_an_open_is_cloned_behind_it_and_holds_no_copy_of_the_owner_lock",
        || {
            use std::os::unix::process::CommandExt;
            crate::exact_child::child_only();
            let state = state("receipt-beside-a-spawn");
            let (notes, note) = std::io::pipe().unwrap();
            let (gate, mut go) = std::io::pipe().unwrap();
            let (note_fd, gate_fd, go_fd) = (note.as_raw_fd(), gate.as_raw_fd(), go.as_raw_fd());
            let mut command = std::process::Command::new("true");
            // SAFETY: the hook runs in the forked child ahead of its `execve`. `close`, `write` and `read` are
            // async-signal-safe. The hook writes from the static byte string `b"c"` and reads into a stack
            // buffer, on descriptors the child inherited; its error carries a raw number and allocates nothing.
            // The spawning thread holds `note` and `gate` open until `Command::spawn` returns, and this case
            // keeps `go` open while waiting for the child's `c` note, so each number names an open pipe end at
            // the fork. The hook closes its copy of the gate's write end first, so its read ends when this
            // process exits with the gate unwritten.
            unsafe {
                command.pre_exec(move || {
                    let mut byte = [0_u8];
                    let let_go = libc::close(go_fd) == 0
                        && libc::write(note_fd, b"c".as_ptr().cast(), 1) == 1
                        && libc::read(gate_fd, byte.as_mut_ptr().cast(), 1) == 1;
                    if let_go {
                        Ok(())
                    } else {
                        Err(std::io::Error::from_raw_os_error(libc::ECANCELED))
                    }
                });
            }
            let seen = std::rc::Rc::new(std::cell::Cell::new(None));
            let told = std::rc::Rc::clone(&seen);
            BEHIND_PARENT.set(Some(Box::new(move || {
                let mut notes = notes;
                let spawner = std::thread::spawn(move || {
                    let expired = std::sync::atomic::AtomicBool::new(false);
                    let quiet = quiet_noting(Duration::from_secs(10), &expired, || {
                        (&note).write_all(b"w").unwrap();
                    });
                    let child = command.spawn();
                    drop((quiet, note, gate));
                    child
                });
                told.set(Some((noted(&mut notes), notes, spawner)));
            })));
            let opened = open(&state.join("receipt"), &state).map(drop);
            BEHIND_PARENT.take();
            let Some((under_the_lock, mut notes, spawner)) = seen.take() else {
                remove(&state);
                panic!("premise: the open runs its hook under the owner lock: {opened:?}");
            };
            let mut last = under_the_lock;
            while last == Ok('w') {
                last = noted(&mut notes);
            }
            let (free, let_go) = match last {
                Ok('c') => (
                    Some(
                        OwnerLock::acquire(&state)
                            .map(drop)
                            .map_err(|error| format!("owner lock: {error}")),
                    ),
                    go.write_all(b"g").map_err(|error| error.kind()),
                ),
                _ => (None, Ok(())),
            };
            drop(go);
            let exited = match spawner.join() {
                Ok(spawned) => spawned
                    .and_then(|mut child| child.wait())
                    .map_err(|error| error.to_string()),
                Err(_) => Err("the spawning thread panicked".to_owned()),
            };
            remove(&state);
            assert_eq!(opened, Ok(()), "the control: the receipt opens");
            assert!(
                exited.as_ref().is_ok_and(|status| status.success()),
                "the spawn's child runs `true` once let go: {exited:?}, behind notes that end in {last:?} and \
                 a gate write of {let_go:?}"
            );
            assert_eq!(
                free,
                Some(Ok(())),
                "the owner lock is free while the child spawned beside the open stands short of its exec"
            );
            assert_eq!(
                under_the_lock,
                Ok('w'),
                "the spawn waits for the open to end, where `c` is a child cloned under the owner lock"
            );
        },
    );
}

/// A state directory whose store holds the record `shard-1`, and a directory beside it that holds `receipt`, a
/// hard link to that record. Returns the state directory, the store and the directory of the link.
fn linked_record(name: &str) -> [std::path::PathBuf; 3] {
    use std::os::unix::fs::DirBuilderExt;
    let state = state(name);
    let store = state.join(STORE_DIR);
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    fs::write(store.join("shard-1"), b"a shard record").unwrap();
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    fs::hard_link(store.join("shard-1"), outside.join("receipt")).unwrap();
    [state, store, outside]
}

fn held_otherwise() -> String {
    format!(
        "receipt: the {STORE_DIR} name resolves otherwise at the alias scan than at this run's first open of it"
    )
}

/// Puts the store back under its name from `aside`, removes a directory that stands in for it, and returns the
/// bytes of its record.
fn record_of_the_store_put_back(store: &Path, aside: &Path) -> Vec<u8> {
    if fs::symlink_metadata(aside).is_ok() {
        let _stand_in = fs::remove_dir(store);
        fs::rename(aside, store).unwrap();
    }
    fs::read(store.join("shard-1")).unwrap()
}

/// `BEHIND_OPEN` moves the store off its name behind the run's first open of it and puts an empty directory
/// there, which stays. The alias scan and the last store check both read the stand-in.
#[test]
fn an_outside_link_to_a_record_is_refused_where_a_stand_in_takes_the_store_s_name_behind_the_first_open_and_stays()
 {
    use std::os::unix::fs::DirBuilderExt;
    let [state, store, outside] = linked_record("receipt-held-stand-in");
    let aside = state.with_extension("store-aside");
    let lock = OwnerLock::acquire(&state).unwrap();
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || {
        fs::rename(&at, &moved).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&at).unwrap();
    })));
    let refused = open_receipt(&outside.join("receipt"), &lock).err();
    let swapped = BEHIND_OPEN.take().is_none();
    drop(lock);
    let record = record_of_the_store_put_back(&store, &aside);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(
        swapped,
        "premise: the stand-in took the store's name behind the first open"
    );
    assert_eq!(
        refused,
        Some(held_otherwise()),
        "the scan listed another directory than the held one"
    );
    assert_eq!(record, b"a shard record", "the record keeps its bytes");
}

/// `BEHIND_OPEN` moves the store off its name, `BEHIND_STORE_LOOKUP` puts it back once the alias scan's lookup
/// found no entry, and `BEHIND_ALIAS` moves it off again, so the scan's lookup and the last store check both read
/// no store while the name was re-pointed between them.
#[test]
fn an_outside_link_to_a_record_is_refused_where_the_store_s_name_is_re_pointed_between_the_scan_s_lookup_and_the_last_check()
 {
    let [state, store, outside] = linked_record("receipt-held-re-pointed");
    let aside = state.with_extension("store-aside");
    let lock = OwnerLock::acquire(&state).unwrap();
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_STORE_LOOKUP.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let refused = open_receipt(&outside.join("receipt"), &lock).err();
    let ran = [
        BEHIND_OPEN.take().is_none(),
        BEHIND_STORE_LOOKUP.take().is_none(),
        BEHIND_ALIAS.take().is_none(),
    ];
    drop(lock);
    let record = record_of_the_store_put_back(&store, &aside);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        ran, [true; 3],
        "premise: the store left its name, came back behind the scan's lookup and left again ahead of the last check"
    );
    assert_eq!(
        refused,
        Some(held_otherwise()),
        "the scan read no store where the run holds one"
    );
    assert_eq!(record, b"a shard record", "the record keeps its bytes");
}

/// `BEHIND_OPEN` puts an empty directory at the store's name, and `BEHIND_STILL_STORE` puts the store back behind
/// the last lookup of its name, where the store client would open it.
#[test]
fn an_outside_link_to_a_record_is_refused_where_the_store_comes_back_behind_the_last_lookup_of_its_name()
 {
    use std::os::unix::fs::DirBuilderExt;
    let [state, store, outside] = linked_record("receipt-held-restored");
    let aside = state.with_extension("store-aside");
    let lock = OwnerLock::acquire(&state).unwrap();
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_OPEN.set(Some(Box::new(move || {
        fs::rename(&at, &moved).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&at).unwrap();
    })));
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_STILL_STORE.set(Some(Box::new(move || {
        fs::remove_dir(&at).unwrap();
        fs::rename(&moved, &at).unwrap();
    })));
    let refused = open_receipt(&outside.join("receipt"), &lock).err();
    let ran = [
        BEHIND_OPEN.take().is_none(),
        BEHIND_STILL_STORE.take().is_none(),
    ];
    drop(lock);
    let record = record_of_the_store_put_back(&store, &aside);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        ran, [true; 2],
        "premise: a stand-in stood at the store's name through the last lookup, and the store came back behind it"
    );
    assert_eq!(
        refused,
        Some(held_otherwise()),
        "the scan listed another directory than the held one"
    );
    assert_eq!(record, b"a shard record", "the record keeps its bytes");
}

/// `BEHIND_PARENT` moves the store off its name behind the run's first open of it. The receipt's path runs through
/// a descriptor of the store and names no entry, so the open reaches its create with the store's name absent.
#[test]
fn a_receipt_at_an_absent_name_in_the_held_store_is_refused_where_the_store_left_its_name() {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-held-parent");
    let store = state.join(STORE_DIR);
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = HeldDirectory::open(&store).unwrap();
    let receipt = held.anchored().join("fresh");
    let aside = state.with_extension("store-aside");
    let (at, moved) = (store.clone(), aside.clone());
    BEHIND_PARENT.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
    let (refused, stages) = staging(|| open_receipt(&receipt, &lock).err());
    let ran = BEHIND_PARENT.take().is_none();
    if ran {
        fs::rename(&aside, &store).unwrap();
    }
    let made = fs::read_dir(&store).unwrap().count();
    drop(held);
    drop(lock);
    let _stray = fs::remove_file(store.join("fresh"));
    remove(&state);
    assert!(
        ran,
        "premise: the store left its name behind the first open"
    );
    assert_eq!(
        refused,
        Some(format!(
            "KESTRIKE_SOAK_RECEIPT names the {STORE_DIR}/fresh record"
        )),
        "the receipt's parent is the held store"
    );
    assert_eq!(stages, 0, "the refusal came ahead of any staged file");
    assert_eq!(made, 0, "the held store holds no entry");
}

#[test]
fn a_store_that_appears_behind_a_first_open_that_found_none_refuses_an_existing_and_a_new_receipt()
{
    use std::os::unix::fs::DirBuilderExt;
    let mut seen = Vec::new();
    for existing in [true, false] {
        let state = state("receipt-held-appears");
        let store = state.join(STORE_DIR);
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let receipt = outside.join("receipt");
        if existing {
            fs::write(&receipt, b"an earlier receipt").unwrap();
        }
        let lock = OwnerLock::acquire(&state).unwrap();
        let at = store.clone();
        let (staged, count) = counting(&outside);
        BEHIND_OPEN.set(Some(Box::new(move || {
            count();
            fs::DirBuilder::new().mode(0o700).create(&at).unwrap();
        })));
        let (refused, stages) = staging(|| open_receipt(&receipt, &lock).err());
        let appeared = BEHIND_OPEN.take().is_none();
        drop(lock);
        let left = (read(&receipt), fs::read_dir(&outside).unwrap().count());
        let stored = fs::read_dir(&store).map(Iterator::count).ok();
        fs::remove_dir_all(&outside).unwrap();
        remove(&state);
        let unnamed = (stages, staged.get());
        seen.push((existing, appeared, unnamed, refused, left, stored));
    }
    let gone = std::io::ErrorKind::NotFound;
    assert_eq!(
        seen,
        [
            (
                true,
                true,
                (0, Some(1)),
                Some(held_otherwise()),
                (Ok(b"an earlier receipt".to_vec()), 1),
                Some(0)
            ),
            (
                false,
                true,
                (1, Some(0)),
                Some(held_otherwise()),
                (Err(gone), 0),
                Some(0)
            ),
        ],
        "(an existing receipt, the store appeared behind the first open, (the files the open staged, the \
         receipt directory's entries while the open validated), the refusal, the receipt's bytes and its \
         directory's entries, the entries of the store that appeared)"
    );
}

#[test]
fn a_new_receipt_whose_directory_link_moves_behind_the_last_store_check_is_refused_and_no_directory_holds_it()
 {
    let state = state("receipt-parent-moves");
    let outside = state.with_extension("receipts");
    let (first, second) = (outside.join("first"), outside.join("second"));
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let link = outside.join("link");
    std::os::unix::fs::symlink(&first, &link).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let (at, target) = (link.clone(), second.clone());
    let (staged, count) = counting(&first);
    BEHIND_STILL_STORE.set(Some(Box::new(move || {
        count();
        fs::remove_file(&at).unwrap();
        std::os::unix::fs::symlink(&target, &at).unwrap();
    })));
    let (refused, stages) = staging(|| open_receipt(&link.join("fresh"), &lock).err());
    let moved = BEHIND_STILL_STORE.take().is_none();
    drop(lock);
    let held = [&first, &second].map(|directory| fs::read_dir(directory).unwrap().count());
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(moved, "premise: the link moved behind the last store check");
    assert_eq!(
        (stages, staged.get()),
        (1, Some(0)),
        "(the files the open staged, the first directory's entries while the staged file was open)"
    );
    assert_eq!(
        refused.as_deref(),
        Some(MOVED),
        "the parent's path names another directory at the publish"
    );
    assert_eq!(held, [0, 0], "neither directory holds an entry");
}

#[test]
fn a_staged_receipt_is_linked_in_the_directory_its_entry_holds_where_its_path_names_another_at_the_publish()
 {
    use std::os::unix::fs::MetadataExt;
    let state = state("receipt-publish-held");
    let outside = state.with_extension("receipts");
    let (first, second) = (outside.join("first"), outside.join("second"));
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let link = outside.join("link");
    std::os::unix::fs::symlink(&first, &link).unwrap();
    let path = link.join("fresh");
    let entry = Entry::of(&path).unwrap();
    let staged = entry.stage(0o022).map_err(|error| error.kind());
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&second, &link).unwrap();
    let published = staged.as_ref().ok().map(|file| {
        let published = entry.publish(file).map_err(|error| error.kind());
        let own = file.metadata().unwrap();
        let linked = fs::symlink_metadata(first.join("fresh"))
            .map(|named| (named.dev(), named.ino()) == (own.dev(), own.ino()))
            .map_err(|error| error.kind());
        (published, linked)
    });
    let held = [&first, &second].map(|directory| fs::read_dir(directory).unwrap().count());
    drop(entry);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        staged.map(drop),
        Ok(()),
        "premise: the scratch directory's file system makes a file with no name"
    );
    assert_eq!(
        published,
        Some((Ok(()), Ok(true))),
        "(the publish, the name in the held directory links the staged file)"
    );
    assert_eq!(
        held,
        [1, 0],
        "the entries of (the directory the entry holds, the directory the path names at the publish)"
    );
}

#[test]
fn a_new_receipt_whose_directory_takes_the_store_s_name_behind_the_last_store_check_is_refused_and_no_directory_holds_it()
 {
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for spelling in [STORE_DIR, "Soak-Store"] {
        let state = state("receipt-directory-takes-store-name");
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let directory = outside.join("directory");
        fs::create_dir(&directory).unwrap();
        let receipt = directory.join("fresh");
        let lock = OwnerLock::acquire(&state).unwrap();
        let named = state.join(spelling);
        let (from, to) = (directory.clone(), named.clone());
        BEHIND_STILL_STORE.set(Some(Box::new(move || {
            fs::rename(&from, &to).unwrap();
            std::os::unix::fs::symlink(&to, &from).unwrap();
        })));
        let (refused, stages) = staging(|| open_receipt(&receipt, &lock).err());
        let took = BEHIND_STILL_STORE.take().is_none();
        drop(lock);
        let held = fs::read_dir(&named).map(Iterator::count).ok();
        fs::remove_dir_all(&outside).unwrap();
        fs::remove_dir_all(&named).unwrap();
        remove(&state);
        seen.push((spelling, took, stages, refused, held));
        let record = format!("KESTRIKE_SOAK_RECEIPT names the {spelling}/fresh record");
        expected.push((spelling, true, 1, Some(record), Some(0)));
    }
    assert_eq!(
        seen, expected,
        "(the name the receipt's directory took, premise: it took the name behind the last store check, the \
         files the open staged, the refusal, the entries of the directory at that name)"
    );
}

#[test]
fn a_new_receipt_in_a_directory_at_another_spelling_of_the_store_s_name_is_refused_under_its_own_name()
 {
    let state = state("receipt-spelling-new");
    let spelled = state.join("Soak-Store");
    fs::create_dir(&spelled).unwrap();
    fs::write(spelled.join("shard-0"), b"a shard record").unwrap();
    let apart = lookup(&state.join(STORE_DIR));
    let (refused, stages) = staging(|| open(&spelled.join("fresh"), &state).err());
    let entries = fs::read_dir(&spelled).unwrap().count();
    let kept = fs::read(spelled.join("shard-0")).unwrap();
    fs::remove_dir_all(&spelled).unwrap();
    remove(&state);
    assert_eq!(
        apart,
        Some(std::io::ErrorKind::NotFound),
        "premise: the scratch directory tells the spellings apart"
    );
    assert_eq!(
        refused.as_deref(),
        Some("KESTRIKE_SOAK_RECEIPT names the Soak-Store/fresh record")
    );
    assert_eq!(stages, 0, "the refusal came ahead of any staged file");
    assert_eq!(
        (entries, kept.as_slice()),
        (1, &b"a shard record"[..]),
        "the directory keeps its one entry and its bytes"
    );
}

#[test]
fn a_new_receipt_whose_publish_fails_for_another_reason_than_a_taken_name_names_the_publish_and_leaves_no_file()
 {
    if !unlink_binds() {
        return;
    }
    let state = state("receipt-publish-refused");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("fresh");
    let lock = OwnerLock::acquire(&state).unwrap();
    let (writable, closed) = (Writable(outside.clone()), outside.clone());
    let (staged, count) = counting(&outside);
    BEHIND_STILL_STORE.set(Some(Box::new(move || {
        count();
        shut(&closed);
    })));
    let (refused, stages) = staging(|| open_receipt(&receipt, &lock).err());
    let shut_behind = BEHIND_STILL_STORE.take().is_none();
    drop(writable);
    drop(lock);
    let entries = fs::read_dir(&outside).unwrap().count();
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(
        shut_behind,
        "premise: the directory refused writes behind the last store check"
    );
    assert_eq!(
        (stages, staged.get()),
        (1, Some(0)),
        "(the files the open staged, the directory's entries while the staged file was open)"
    );
    let denied = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        refused,
        Some(format!(
            "receipt: publishing {}: {denied}",
            receipt.display()
        ))
    );
    assert_eq!(entries, 0, "the directory holds no entry");
}

#[test]
fn a_link_that_reports_an_error_is_judged_by_what_the_receipt_s_name_holds_and_by_the_staged_file_s_link_count()
 {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    const UNREAD: &str = "the name cannot be read";
    const REPOINTED: &str = "the receipt's directory moved and another took its path";
    let binds = lookup_binds();
    type Behind = fn(&Path);
    let rows: [(&str, Behind); 8] = [
        ("the name links the staged file", |_| {}),
        (REPOINTED, |at| {
            let parent = at.parent().unwrap();
            fs::rename(parent, parent.with_extension("moved")).unwrap();
            fs::create_dir(parent).unwrap();
        }),
        ("another writer's file took the name", |at| {
            let written = at.with_extension("written");
            fs::write(&written, b"another writer's file").unwrap();
            fs::rename(&written, at).unwrap();
        }),
        ("the name is gone", |at| fs::remove_file(at).unwrap()),
        ("another writer renamed the receipt away", |at| {
            fs::rename(at, at.with_extension("aside")).unwrap();
        }),
        ("a symbolic link to the staged file took the name", |at| {
            let aside = at.with_extension("aside");
            fs::rename(at, &aside).unwrap();
            std::os::unix::fs::symlink(&aside, at).unwrap();
        }),
        ("the opened name's metadata read finds no entry", |_| {
            UNREAD_NAME.set(Some(libc::ENOENT));
        }),
        (UNREAD, |at| {
            fs::set_permissions(at.parent().unwrap(), fs::Permissions::from_mode(0o000)).unwrap();
        }),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (row, behind) in rows {
        if row == UNREAD && !binds {
            continue;
        }
        let state = state("receipt-link-outcome");
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let receipt = outside.join("fresh");
        let writable = Writable(outside.clone());
        let linked = std::rc::Rc::new(std::cell::Cell::new(None));
        let (into, at) = (linked.clone(), receipt.clone());
        BEHIND_LINK.set(Some(Box::new(move |made| {
            into.set(Some(made.is_ok()));
            made?;
            behind(&at);
            Err(io::Error::from_raw_os_error(libc::EIO))
        })));
        let opened = open(&receipt, &state);
        drop((writable, UNREAD_NAME.take()));
        let moved = outside.with_extension("moved");
        let named = opened.as_ref().ok().map(|file| {
            let own = file.metadata().unwrap();
            [&receipt, &moved.join("fresh")].map(|at| {
                fs::symlink_metadata(at)
                    .is_ok_and(|named| (named.dev(), named.ino()) == (own.dev(), own.ino()))
            })
        });
        let left = (read(&receipt), fs::read_dir(&outside).unwrap().count());
        fs::remove_dir_all(&outside).unwrap();
        if row == REPOINTED {
            fs::remove_dir_all(&moved).unwrap();
        }
        remove(&state);
        seen.push((row, linked.get(), opened.err(), named, left));
        let failed = format!(
            "receipt: publishing {}: {}",
            receipt.display(),
            io::Error::from_raw_os_error(libc::EIO)
        );
        let linked = format!("{failed}, and the receipt may stand: the staged file holds a link");
        let (refusal, named, left) = match row {
            "the name links the staged file" => (None, Some([true, false]), (Ok(Vec::new()), 1)),
            REPOINTED => {
                let gone = Err(std::io::ErrorKind::NotFound);
                (None, Some([false, true]), (gone, 0))
            }
            "another writer's file took the name" => {
                let kept = Ok(b"another writer's file".to_vec());
                (Some(failed), None, (kept, 1))
            }
            "the name is gone" => {
                let gone = Err(std::io::ErrorKind::NotFound);
                (Some(failed), None, (gone, 0))
            }
            "another writer renamed the receipt away" => {
                let gone = Err(std::io::ErrorKind::NotFound);
                (Some(linked), None, (gone, 1))
            }
            "a symbolic link to the staged file took the name" => {
                (Some(linked), None, (Ok(Vec::new()), 2))
            }
            "the opened name's metadata read finds no entry" => {
                let absent = io::Error::from_raw_os_error(libc::ENOENT);
                let may_stand = format!("{failed}, and the receipt may stand: {absent}");
                (Some(may_stand), None, (Ok(Vec::new()), 1))
            }
            _ => {
                let denied = io::Error::from_raw_os_error(libc::EACCES);
                let may_stand = format!("{failed}, and the receipt may stand: {denied}");
                (Some(may_stand), None, (Ok(Vec::new()), 1))
            }
        };
        expected.push((row, Some(true), refusal, named, left));
    }
    assert_eq!(
        seen, expected,
        "(what stands behind the link, premise: the link was made ahead of its error, the open's refusal, the \
         returned file is linked at [the receipt's path, its name in the directory moved aside], the bytes at \
         the receipt's path and the entries of the directory at its parent's path)"
    );
}

#[test]
fn a_receipt_path_at_or_past_the_path_limit_is_refused_and_one_byte_under_it_opens() {
    use std::os::unix::fs::MetadataExt;
    let state = state("receipt-path-limit");
    let outside = state.with_extension("receipts");
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    let room = |parent: &Path| limit.saturating_sub(parent.as_os_str().len() + 1);
    let mut parent = outside.clone();
    while room(&parent) > 250 {
        parent.push("d".repeat(200));
    }
    let room = room(&parent);
    if room < 2 {
        remove(&state);
        let _written = writeln!(
            std::io::stderr(),
            "not run: the scratch path leaves no room for a name one byte under the path limit"
        );
        return;
    }
    fs::create_dir(&outside).unwrap();
    fs::create_dir_all(&parent).unwrap();
    let [over, at, under] = [room + 1, room, room - 1].map(|len| parent.join("r".repeat(len)));
    let lengths = [&over, &at, &under].map(|path| path.as_os_str().len());
    let refused = [&over, &at].map(|path| staging(|| open(path, &state).err()));
    let after_refusals = fs::read_dir(&parent).unwrap().count();
    let (staged, count) = counting(&parent);
    BEHIND_OPEN.set(Some(Box::new(count)));
    let (opened, stages) = staging(|| open(&under, &state));
    let unnamed = (BEHIND_OPEN.take().is_none(), stages, staged.get());
    let named = opened.as_ref().map_err(Clone::clone).map(|file| {
        let own = file.metadata().unwrap();
        fs::symlink_metadata(&under)
            .map(|named| (named.dev(), named.ino()) == (own.dev(), own.ino()))
            .map_err(|error| error.kind())
    });
    let after_open = fs::read_dir(&parent).unwrap().count();
    drop(opened);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        lengths,
        [limit + 1, limit, limit - 1],
        "premise: one path a byte past the limit, one at it and one a byte under it"
    );
    assert_eq!(
        refused,
        [&over, &at].map(|path| {
            let held = path.as_os_str().len();
            let refusal = format!(
                "receipt: the path holds {held} bytes, and a path holds at most {} bytes",
                limit - 1
            );
            (Some(refusal), 0)
        }),
        "(the refusal, the files the open staged) of the path past the limit and of the path at it"
    );
    assert_eq!(after_refusals, 0, "the refused paths leave no entry");
    assert_eq!(
        (unnamed, named, after_open),
        ((true, 1, Some(0)), Ok(Ok(true)), 1),
        "((the hook ran while the open validated, the files the open staged, the directory's entries while the \
         staged file was open), the requested path names the file the open returned, the directory's entries \
         behind the open)"
    );
}

#[test]
fn a_receipt_in_a_directory_at_another_spelling_of_the_store_s_name_is_refused_where_the_store_stands_too()
 {
    use std::os::unix::fs::DirBuilderExt;
    let state = state("receipt-spelling-beside-store");
    let (store, spelled) = (state.join(STORE_DIR), state.join("Soak-Store"));
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    fs::create_dir(&spelled).unwrap();
    fs::write(spelled.join("shard-0"), b"a shard record").unwrap();
    fs::write(state.join("SOAK-STORE"), b"a regular file").unwrap();
    let apart = lookup(&store.join("shard-0"));
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let link = outside.join("link");
    std::os::unix::fs::symlink(&spelled, &link).unwrap();
    let (fresh, stages) = staging(|| open(&spelled.join("fresh"), &state).err());
    let through = open(&link.join("fresh"), &state).err();
    let existing = open(&spelled.join("shard-0"), &state).err();
    let kept = fs::read(spelled.join("shard-0")).unwrap();
    let entries = fs::read_dir(&spelled).unwrap().count();
    let (control, staged) = staging(|| open(&outside.join("receipt"), &state).map(drop));
    fs::remove_dir_all(&outside).unwrap();
    fs::remove_dir_all(&spelled).unwrap();
    remove(&state);
    assert_eq!(
        apart,
        Some(std::io::ErrorKind::NotFound),
        "premise: the scratch directory tells the spellings apart"
    );
    let refused = |name: &str| {
        Some(format!(
            "KESTRIKE_SOAK_RECEIPT names the Soak-Store/{name} record"
        ))
    };
    assert_eq!(
        (fresh, stages, through, existing),
        (refused("fresh"), 0, refused("fresh"), refused("shard-0")),
        "(a new receipt in the directory and the files its open staged, the same receipt through a link to the \
         directory, an existing file of the directory)"
    );
    assert_eq!(
        (entries, kept.as_slice()),
        (1, &b"a shard record"[..]),
        "the directory keeps its one entry and its bytes"
    );
    assert_eq!(
        (control, staged),
        (Ok(()), 1),
        "the control: a receipt outside opens beside the store, the directory at another spelling and a file at a \
         third"
    );
}

#[test]
fn a_new_receipt_is_refused_where_eintr_spends_the_retries_of_its_umask_read_or_of_its_unnamed_open()
 {
    use crate::bind::{INTERRUPTED, OPEN_RETRIES};
    use std::os::unix::fs::MetadataExt;
    const READ: &str = "the umask's first read";
    const OPEN: &str = "the unnamed file's open";
    let state = state("receipt-interrupted");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for site in [READ, OPEN] {
        for scripted in [OPEN_RETRIES + 1, OPEN_RETRIES] {
            let path = outside.join(format!("fresh-{}", seen.len()));
            if site == READ {
                INTERRUPTED_READS.set(scripted);
            } else {
                BEHIND_UMASK.set(Some(Box::new(move || INTERRUPTED.set(scripted))));
            }
            let (opened, stages) = staging(|| open(&path, &state));
            let left = INTERRUPTED_READS.replace(0) + INTERRUPTED.replace(0);
            let hooked = BEHIND_UMASK.take().is_none();
            let named = opened.map(|file| {
                let own = file.metadata().unwrap();
                fs::symlink_metadata(&path)
                    .is_ok_and(|named| (named.dev(), named.ino()) == (own.dev(), own.ino()))
            });
            seen.push((site, scripted, scripted - left, hooked, stages, named));
            let refusal = if site == READ {
                let interrupted = io::Error::from_raw_os_error(libc::EINTR);
                format!("receipt: {UMASK_SOURCE}: {interrupted}")
            } else {
                cannot(&path, libc::EINTR)
            };
            expected.push(if scripted > OPEN_RETRIES {
                let stages = usize::from(site == OPEN);
                (site, scripted, scripted, true, stages, Err(refusal))
            } else {
                (site, scripted, scripted, true, 1, Ok(true))
            });
        }
    }
    let entries = fs::read_dir(&outside).unwrap().count();
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        seen, expected,
        "(the call whose attempts end with EINTR, the attempts scripted, the interrupted attempts the open made, \
         no hook was left unrun, the files the open staged, the receipt's name links the returned file or the \
         refusal)"
    );
    assert_eq!(entries, 2, "the two receipts whose last retry succeeded");
}

/// Each `sites` hook sets `UNREPORTED` before `open_receipt` requests the mount ID at the named site.
#[test]
fn a_receipt_is_refused_where_a_mount_id_cannot_be_read_and_no_file_is_made_or_truncated() {
    use crate::bind::UNREPORTED;
    use std::os::unix::fs::DirBuilderExt;
    type Arm = fn(Box<dyn FnOnce()>);
    const STATE: &str = "the state directory's";
    const ENTRY: &str = "a store entry's";
    let sites: [(&str, Arm); 5] = [
        (STATE, |unreported| unreported()),
        ("the store's at the scan", |unreported| {
            BEHIND_FIXED.set(Some(unreported));
        }),
        (ENTRY, |unreported| {
            BEHIND_STORE_LISTING.set(Some(unreported));
        }),
        ("the store's at the last lookup of its name", |unreported| {
            BEHIND_ALIAS.set(Some(unreported));
        }),
        ("the held store's", |unreported| {
            BEHIND_STILL_STORE.set(Some(unreported));
        }),
    ];
    let unsupported = io::Error::from(io::ErrorKind::Unsupported);
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (site, arm) in sites {
        for existing in [true, false] {
            let state = state("receipt-unreported-mount");
            let store = state.join(STORE_DIR);
            fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
            let shard = store.join("shard-1");
            fs::write(&shard, b"a shard record").unwrap();
            let outside = state.with_extension("receipts");
            fs::create_dir(&outside).unwrap();
            let receipt = outside.join("receipt");
            if existing {
                fs::write(&receipt, b"kept").unwrap();
            }
            let lock = Held::acquire(&state).unwrap();
            arm(Box::new(|| UNREPORTED.set(libc::STATX_MNT_ID)));
            let refused = open_receipt(&receipt, &lock).err();
            let cleared = UNREPORTED.replace(0);
            drop((
                BEHIND_FIXED.take(),
                BEHIND_STORE_LISTING.take(),
                BEHIND_ALIAS.take(),
                BEHIND_STILL_STORE.take(),
            ));
            drop(lock);
            let left = (read(&receipt), fs::read_dir(&outside).unwrap().count());
            fs::remove_dir_all(&outside).unwrap();
            remove(&state);
            seen.push((site, existing, cleared, refused, left));
            let text = match site {
                STATE => format!("receipt: the state directory: {unsupported}"),
                ENTRY => format!("receipt: {}: {unsupported}", shard.display()),
                _ => format!("receipt: the {STORE_DIR} directory: {unsupported}"),
            };
            let left = if existing {
                (Ok(b"kept".to_vec()), 1)
            } else {
                (Err(std::io::ErrorKind::NotFound), 0)
            };
            expected.push((site, existing, libc::STATX_MNT_ID, Some(text), left));
        }
    }
    assert_eq!(
        seen, expected,
        "(the place whose mount ID the open reads first without one, the receipt exists ahead of the open, \
         premise: the answers lost the mount ID during the open, the refusal, the bytes at the receipt's name \
         and the entries of its directory)"
    );
}

const MOUNT_DEADLINE: Duration = Duration::from_secs(60);
const MOUNT_STOP: Duration = Duration::from_secs(10);
const OPENED: i32 = 40;
const REFUSED: i32 = 41;
const NO_LOCK: i32 = 42;
const UNBOUND: i32 = 43;
const ONE_MOUNT: i32 = 44;
const UNREMOVED: i32 = 45;
const UNPLACED: i32 = 46;

/// The forked copy returns [`REFUSED`] even if writing the refusal text to `note` fails.
fn noted_open(receipt: &Path, lock: &OwnerLock, note: &Path) -> i32 {
    match open_receipt(receipt, lock) {
        Ok(_) => OPENED,
        Err(text) => {
            let _written = fs::write(note, text);
            REFUSED
        }
    }
}

/// With `dead`, `covered_open` removes the covering directory behind the bind, so the mount's root lists no entry
/// and its listing fails with `ENOENT`.
fn covered_open(
    state: &Path,
    receipt: &Path,
    cover: Option<(&Path, &Path)>,
    dead: bool,
    note: &Path,
) -> i32 {
    use crate::bind::configfs_pin_tests::{mount_code, own_user_namespace};
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    if let Some((cover, over)) = cover {
        if let Err(code) = mount_code(cover, over, c"", libc::MS_BIND) {
            return code;
        }
        if dead && fs::remove_dir(cover).is_err() {
            return UNREMOVED;
        }
    }
    match Held::acquire(state) {
        Ok(lock) => noted_open(receipt, &lock, note),
        Err(_) => NO_LOCK,
    }
}

/// A dedicated child isolates the fork from the test runner.
#[test]
fn a_store_record_under_a_mount_point_refuses_a_receipt_that_links_it_and_keeps_its_bytes() {
    run_body(
        "soak::receipt::tests::a_store_record_under_a_mount_point_refuses_a_receipt_that_links_it_and_keeps_its_bytes",
        MOUNT_DEADLINE,
        || {
            use std::os::unix::fs::DirBuilderExt;
            let until = Instant::now() + (MOUNT_DEADLINE - MOUNT_STOP);
            let mut seen = Vec::new();
            let mut expected = Vec::new();
            const DEAD: &str = "the store, by a directory removed behind the bind";
            const STATE_RECORD: &str = "a state record";
            for covered in ["nothing", "the record", STATE_RECORD, "the store", DEAD] {
                let state = state("receipt-covered-record");
                let store = state.join(STORE_DIR);
                fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
                let shard = store.join("shard-1");
                fs::write(&shard, b"a shard record").unwrap();
                let mappings = state.join(MAPPINGS_NAME);
                fs::write(&mappings, b"the mappings record").unwrap();
                let outside = state.with_extension("receipts");
                fs::create_dir(&outside).unwrap();
                let (receipt, cover, empty, note) = (
                    outside.join("receipt"),
                    outside.join("cover"),
                    outside.join("empty"),
                    outside.join("note"),
                );
                let linked = if covered == STATE_RECORD {
                    &mappings
                } else {
                    &shard
                };
                fs::hard_link(linked, &receipt).unwrap();
                fs::write(&cover, b"a covering file").unwrap();
                fs::DirBuilder::new().mode(0o700).create(&empty).unwrap();
                let (over, text) = match covered {
                    "the record" => (
                        Some((cover.as_path(), shard.as_path())),
                        format!("receipt: {}: {MOUNTED}", shard.display()),
                    ),
                    STATE_RECORD => (
                        Some((cover.as_path(), mappings.as_path())),
                        format!("receipt: {}: {MOUNTED}", mappings.display()),
                    ),
                    "the store" | DEAD => (
                        Some((empty.as_path(), store.as_path())),
                        format!("receipt: {}: {MOUNTED}", store.display()),
                    ),
                    _ => (
                        None,
                        "KESTRIKE_SOAK_RECEIPT names the soak-store/shard-1 record".to_owned(),
                    ),
                };
                let dead = covered == DEAD;
                let code =
                    in_a_copy_by(until, || covered_open(&state, &receipt, over, dead, &note));
                let refusal = fs::read_to_string(&note).ok();
                let kept = [&shard, &mappings].map(|record| fs::read(record).unwrap());
                fs::remove_dir_all(&outside).unwrap();
                remove(&state);
                seen.push((covered, code, refusal, kept));
                let records = [&b"a shard record"[..], b"the mappings record"].map(<[u8]>::to_vec);
                expected.push((covered, REFUSED, Some(text), records));
            }
            let (unmounted, ran): (Vec<_>, Vec<_>) =
                (seen.into_iter().zip(expected)).partition(|((_, code, ..), _)| *code == NO_MOUNT);
            let (seen, expected): (Vec<_>, Vec<_>) = ran.into_iter().unzip();
            assert_eq!(
                seen, expected,
                "each row whose mount the host made: (what a mount covers ahead of the run: nothing, the record \
                 with a file, the mappings record with a file, the store with an empty directory, the store \
                 with a directory then removed; the copy's exit code; the refusal; the bytes of the shard \
                 record and of the mappings record)"
            );
            if !unmounted.is_empty() {
                not_run("this host refuses a mount in a user and mount namespace");
            }
        },
    );
}

const AHEAD: &str = "ahead of the run, and unbound behind its first open";
const BEHIND_FIRST: &str = "behind the run's first open";
const BEHIND_SCAN: &str = "behind the alias scan";

fn unbound(over: &Path) -> Result<(), i32> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(over.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::umount2(path.as_ptr(), libc::MNT_DETACH) } != 0 {
        return Err(crate::bind::configfs_pin_tests::MOUNT_FAILED);
    }
    Ok(())
}

fn two_mounts(store: &Path, state: &Path) -> io::Result<bool> {
    let [named, above] =
        [store, state].map(|path| HeldDirectory::open(path).and_then(|held| held.place()));
    Ok(named?.mount != above?.mount)
}

fn bound_open(state: &Path, receipt: &Path, when: &str, note: &Path) -> i32 {
    use crate::bind::configfs_pin_tests::{mount_code, own_user_namespace};
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    let store = state.join(STORE_DIR);
    let bind = |over: &Path| mount_code(over, over, c"", libc::MS_BIND);
    if when == AHEAD {
        if let Err(code) = bind(&store) {
            return code;
        }
        match two_mounts(&store, state) {
            Ok(true) => {}
            Ok(false) => return ONE_MOUNT,
            Err(_) => return UNPLACED,
        }
    }
    let Ok(lock) = Held::acquire(state) else {
        return NO_LOCK;
    };
    let changed = std::rc::Rc::new(std::cell::Cell::new(None));
    let (into, over) = (changed.clone(), store.clone());
    let change: Box<dyn FnOnce()> = if when == AHEAD {
        Box::new(move || into.set(Some(unbound(&over))))
    } else {
        Box::new(move || into.set(Some(bind(&over))))
    };
    if when == BEHIND_SCAN {
        BEHIND_ALIAS.set(Some(change));
    } else {
        BEHIND_PARENT.set(Some(change));
    }
    let code = noted_open(receipt, &lock, note);
    match (changed.get(), two_mounts(&store, state)) {
        (None, _) => UNBOUND,
        (Some(Err(code)), _) => code,
        (Some(Ok(())), Err(_)) => UNPLACED,
        (Some(Ok(())), Ok(two)) if (when == AHEAD) == two => ONE_MOUNT,
        (Some(Ok(())), Ok(_)) => code,
    }
}

#[test]
fn a_store_bound_over_itself_around_the_run_s_first_open_or_behind_the_scan_refuses_the_receipt() {
    run_body(
        "soak::receipt::tests::a_store_bound_over_itself_around_the_run_s_first_open_or_behind_the_scan_refuses_the_receipt",
        MOUNT_DEADLINE,
        || {
            use std::os::unix::fs::DirBuilderExt;
            let until = Instant::now() + (MOUNT_DEADLINE - MOUNT_STOP);
            let mut seen = Vec::new();
            let mut expected = Vec::new();
            for when in [AHEAD, BEHIND_FIRST, BEHIND_SCAN] {
                let state = state("receipt-store-bound");
                let store = state.join(STORE_DIR);
                fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
                fs::write(store.join("shard-1"), b"a shard record").unwrap();
                let outside = state.with_extension("receipts");
                fs::create_dir(&outside).unwrap();
                let (receipt, note) = (outside.join("receipt"), outside.join("note"));
                fs::write(&receipt, b"an earlier receipt").unwrap();
                let code = in_a_copy_by(until, || bound_open(&state, &receipt, when, &note));
                let refusal = fs::read_to_string(&note).ok();
                let kept = fs::read(&receipt).unwrap();
                fs::remove_dir_all(&outside).unwrap();
                remove(&state);
                seen.push((when, code, refusal, kept));
                let text = match when {
                    AHEAD => held_otherwise(),
                    BEHIND_FIRST => format!("receipt: {}: {MOUNTED}", store.display()),
                    _ => store_moved(),
                };
                expected.push((when, REFUSED, Some(text), b"an earlier receipt".to_vec()));
            }
            let (unmounted, ran): (Vec<_>, Vec<_>) =
                (seen.into_iter().zip(expected)).partition(|((_, code, ..), _)| *code == NO_MOUNT);
            let (seen, expected): (Vec<_>, Vec<_>) = ran.into_iter().unzip();
            assert_eq!(
                seen, expected,
                "each row whose mount the host made: (when the store is bound over itself, the copy's exit code, \
                 the refusal, the receipt's bytes)"
            );
            if !unmounted.is_empty() {
                not_run("this host refuses a mount in a user and mount namespace");
            }
        },
    );
}

fn counted(directory: &Path) -> usize {
    let entries: Result<Vec<_>, _> = fs::read_dir(directory).unwrap().collect();
    entries.unwrap().len()
}

fn filled(directory: &Path, total: usize) {
    for entry in counted(directory)..total {
        fs::File::create_new(directory.join(format!("entry-{entry}"))).unwrap();
    }
}

#[test]
fn a_receipt_beside_a_state_or_store_directory_with_one_name_past_the_listing_s_limit_is_refused_and_keeps_its_bytes()
 {
    use std::os::unix::fs::DirBuilderExt;
    const LIMIT: usize = 16_384;
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (named, in_store) in [("state", false), (STORE_DIR, true)] {
        let state = state("receipt-listing-limit");
        let store = state.join(STORE_DIR);
        if in_store {
            fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
        }
        let outside = state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let (existing, absent) = (outside.join("existing"), outside.join("absent"));
        fs::write(&existing, b"an earlier receipt").unwrap();
        let lock = Held::acquire(&state).unwrap();
        let listed = if in_store { &store } else { &state };
        filled(listed, LIMIT);
        let at_limit = (
            counted(listed),
            [&existing, &absent].map(|receipt| open_receipt(receipt, &lock).map(drop)),
        );
        fs::remove_file(&absent).unwrap();
        filled(listed, LIMIT + 1);
        let scanned = std::rc::Rc::new(std::cell::Cell::new(false));
        let behind = scanned.clone();
        BEHIND_STATE_LISTING.set(Some(Box::new(move || behind.set(true))));
        let standing = open_receipt(&existing, &lock).map(drop);
        drop(BEHIND_STATE_LISTING.take());
        let (created, staged) = staging(|| open_receipt(&absent, &lock).map(drop));
        let past = (counted(listed), [standing, created]);
        let kept = fs::read(&existing).unwrap();
        let made = lookup(&absent);
        drop(lock);
        fs::remove_dir_all(&outside).unwrap();
        remove(&state);
        seen.push((named, at_limit, past, (scanned.get(), staged), kept, made));
        let refused = Err(format!(
            "receipt: the {named} directory: the listing holds more than {LIMIT} entries"
        ));
        expected.push((
            named,
            (LIMIT, [Ok(()), Ok(())]),
            (LIMIT + 1, [refused.clone(), refused]),
            (in_store, usize::from(in_store)),
            b"an earlier receipt".to_vec(),
            Some(std::io::ErrorKind::NotFound),
        ));
    }
    assert_eq!(
        seen, expected,
        "(the directory, (its entries at the limit, the opens of an existing receipt and of an absent one), the \
         same with one entry more, (the existing receipt's scan passed its state listing, the files the absent \
         receipt's open staged), the existing receipt's bytes, the lookup of the absent receipt's name)"
    );
}

fn soft_file_size_limit(soft: u64) {
    let mut limit = std::mem::MaybeUninit::<libc::rlimit>::zeroed();
    // SAFETY: `limit` is writable storage for one `rlimit`, which `getrlimit` fills before `assume_init`
    // reads it, and `setrlimit` reads the changed copy.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, limit.as_mut_ptr()), 0);
        let mut limit = limit.assume_init();
        limit.rlim_cur = soft;
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
    }
}

#[test]
fn a_receipt_whose_file_takes_no_further_block_is_refused_at_the_open_and_keeps_its_bytes() {
    in_child(
        "soak::receipt::tests::a_receipt_whose_file_takes_no_further_block_is_refused_at_the_open_and_keeps_its_bytes",
        || {
            const EARLIER: &[u8] = b"an earlier run's receipt\n";
            let state = state("receipt-no-room");
            let outside = state.with_extension("receipts");
            fs::create_dir(&outside).unwrap();
            let lock = OwnerLock::acquire(&state).unwrap();
            let (standing, fresh) = (outside.join("standing"), outside.join("fresh"));
            fs::write(&standing, EARLIER).unwrap();
            let (in_place, link) = (outside.join("in-place"), outside.join("link"));
            fs::write(&in_place, EARLIER).unwrap();
            std::os::unix::fs::symlink(&in_place, &link).unwrap();
            assert!(
                crate::storage::device::connect::file_size_signal_blocked(),
                "premise: a write past the limit returns EFBIG on this thread"
            );
            let stood = EARLIER.len() as u64;
            let rows = [
                (&standing, stood),
                (&standing, 4095),
                (&standing, 4096),
                (&fresh, stood),
                (&fresh, 4095),
                (&fresh, 4096),
                (&link, stood + 4095),
                (&link, stood + 4096),
            ];
            let allocated = fs::metadata(&standing).unwrap().blocks();
            let seen = rows.map(|(path, limit)| {
                soft_file_size_limit(limit);
                let (refused, stages) = staging(|| open_receipt(path, &lock).err());
                (refused, stages, read(path))
            });
            let grown = fs::metadata(&standing).unwrap().blocks() - allocated;
            let entries = counted(&outside);
            drop(lock);
            fs::remove_dir_all(&outside).unwrap();
            remove(&state);
            let full = std::io::Error::from_raw_os_error(libc::EFBIG);
            let refused = |path: &Path| {
                Some(format!(
                    "{} has no room for a first line: {full}",
                    path.display()
                ))
            };
            let absent = || Err(std::io::ErrorKind::NotFound);
            assert_eq!(
                seen,
                [
                    (refused(&standing), 0, Ok(EARLIER.to_vec())),
                    (refused(&standing), 0, Ok(EARLIER.to_vec())),
                    (None, 0, Ok(EARLIER.to_vec())),
                    (refused(&fresh), 1, absent()),
                    (refused(&fresh), 1, absent()),
                    (None, 1, Ok(Vec::new())),
                    (refused(&link), 0, Ok(EARLIER.to_vec())),
                    (None, 0, Ok(EARLIER.to_vec())),
                ],
                "(the refusal, the files the open staged, the bytes at the receipt's name) under a file size \
                 limit of 25, 4,095 and 4,096 bytes, for a standing receipt of 25 bytes, whose run writes a \
                 partial file from its first byte, and for an absent receipt; and under a limit of 4,095 and \
                 of 4,096 bytes past the end of a receipt of 25 bytes opened through a symbolic link, which \
                 takes its lines in place"
            );
            assert_eq!(
                grown, 0,
                "the 512-byte blocks the opens added to the standing receipt"
            );
            assert_eq!(
                entries, 4,
                "the refused opens leave the two standing receipts and the link alone, and the admitted one \
                 made the absent"
            );
        },
    );
}

#[test]
fn an_append_inside_the_open_s_room_check_stands_behind_the_standing_receipt_s_bytes() {
    const EARLIER: &[u8] = b"an earlier run's receipt\n";
    const APPENDED: &[u8] = b"a line another writer appended\n";
    let state = state("receipt-room-append");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let standing = outside.join("standing");
    fs::write(&standing, EARLIER).unwrap();
    let link = outside.join("link");
    std::os::unix::fs::symlink(&standing, &link).unwrap();
    let at = standing.clone();
    BEHIND_END.set(Some(Box::new(move || {
        let mut other = fs::OpenOptions::new().append(true).open(&at).unwrap();
        other.write_all(APPENDED).unwrap();
    })));
    let opened = open_receipt(&link, &lock).map(drop);
    let appended = BEHIND_END.take().is_none();
    let held = read(&standing);
    drop(lock);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(
        appended,
        "premise: the other writer appended behind the check's read of the receipt's length"
    );
    assert_eq!(opened, Ok(()));
    assert_eq!(
        held,
        Ok([EARLIER, APPENDED].concat()),
        "the open leaves the standing receipt's bytes and the appended line"
    );
}

#[test]
fn a_record_the_last_check_alone_refuses_is_refused_ahead_of_the_room_check() {
    in_child(
        "soak::receipt::tests::a_record_the_last_check_alone_refuses_is_refused_ahead_of_the_room_check",
        || {
            const RECORD: &[u8] = b"a record";
            let state = state("receipt-record-ahead-of-room");
            let store = state.join(STORE_DIR);
            fs::create_dir(&store).unwrap();
            let outside = state.with_extension("receipts");
            fs::create_dir(&outside).unwrap();
            let lock = OwnerLock::acquire(&state).unwrap();
            let aside = state.with_extension("record-aside");
            let receipt = outside.join("receipt");
            assert!(
                crate::storage::device::connect::file_size_signal_blocked(),
                "premise: a write past the limit returns EFBIG on this thread"
            );
            let rows = [
                (store.join("shard-0"), format!("{STORE_DIR}/shard-0")),
                (state.join(MAPPINGS_NAME), MAPPINGS_NAME.to_owned()),
                (state.join(REFUSAL), REFUSAL.to_owned()),
            ];
            let seen = rows.map(|(record, name)| {
                fs::write(&record, RECORD).unwrap();
                std::os::unix::fs::symlink(&record, &receipt).unwrap();
                let (at, moved) = (record.clone(), aside.clone());
                BEHIND_OPEN.set(Some(Box::new(move || fs::rename(&at, &moved).unwrap())));
                let (at, moved) = (record.clone(), aside.clone());
                BEHIND_ALIAS.set(Some(Box::new(move || fs::rename(&moved, &at).unwrap())));
                BEHIND_END.set(Some(Box::new(|| {})));
                soft_file_size_limit(RECORD.len() as u64);
                let refused = open_receipt(&receipt, &lock).err();
                soft_file_size_limit(1 << 20);
                let moved = BEHIND_OPEN.take().is_none() && BEHIND_ALIAS.take().is_none();
                let unentered = BEHIND_END.take().is_some();
                let kept = read(&record);
                fs::remove_file(&receipt).unwrap();
                fs::remove_file(&record).unwrap();
                (name, moved, unentered, refused, kept)
            });
            drop(lock);
            fs::remove_dir(&outside).unwrap();
            remove(&state);
            for (name, moved, unentered, refused, kept) in seen {
                assert!(
                    moved,
                    "{name}: premise: the record stood aside through the scan and back for the last checks"
                );
                assert!(
                    unentered,
                    "{name}: the room check read no length of the record: its hook behind that read stands"
                );
                assert_eq!(
                    refused,
                    Some(format!("KESTRIKE_SOAK_RECEIPT names the {name} record")),
                    "{name}: under a file size limit at the record's length the record's refusal comes, and \
                     the room check's would come from a check that ran first"
                );
                assert_eq!(
                    kept,
                    Ok(RECORD.to_vec()),
                    "{name}: the record keeps its bytes"
                );
            }
        },
    );
}

const FRACTION: u32 = 123_456_789;

#[test]
fn a_standing_receipt_that_a_run_opens_and_does_not_write_keeps_its_modification_time() {
    let state = state("receipt-standing-time");
    let receipt = state.join("receipt");
    fs::write(&receipt, b"the previous run's receipt lines\n").unwrap();
    let earlier = std::time::SystemTime::UNIX_EPOCH + Duration::new(1_797_501_600, FRACTION);
    fs::File::options()
        .write(true)
        .open(&receipt)
        .unwrap()
        .set_modified(earlier)
        .unwrap();
    let before = fs::metadata(&receipt).unwrap();
    let opened = open(&receipt, &state).map(drop);
    let behind = fs::metadata(&receipt).unwrap();
    remove(&state);
    assert_eq!(
        before.mtime_nsec(),
        i64::from(FRACTION),
        "premise: the file system keeps the seeded fraction of a second"
    );
    assert_eq!(
        opened,
        Ok(()),
        "premise: the open admits the standing receipt"
    );
    assert_eq!(
        (behind.len(), behind.mtime(), behind.mtime_nsec()),
        (before.len(), before.mtime(), before.mtime_nsec()),
        "(the receipt's length, its modification time in seconds and in nanoseconds) behind an open that \
         wrote no byte"
    );
}

#[test]
fn a_standing_receipt_whose_reservation_fails_behind_a_moved_time_keeps_its_modification_time() {
    let state = state("receipt-refused-time");
    let receipt = state.join("receipt");
    fs::write(&receipt, b"the previous run's receipt lines\n").unwrap();
    let earlier = std::time::SystemTime::UNIX_EPOCH + Duration::new(1_797_501_600, FRACTION);
    fs::File::options()
        .write(true)
        .open(&receipt)
        .unwrap()
        .set_modified(earlier)
        .unwrap();
    let before = fs::metadata(&receipt).unwrap();
    let link = state.join("link");
    std::os::unix::fs::symlink(&receipt, &link).unwrap();
    let seen = [libc::ENOSPC, libc::EOPNOTSUPP].map(|code| {
        BEHIND_RESERVATION.set(Some(Box::new(move |file: &File| {
            file.set_modified(earlier + Duration::from_secs(86_400))
                .unwrap();
            io::Error::from_raw_os_error(code)
        })));
        let opened = open(&link, &state).map(drop);
        let reserved = BEHIND_RESERVATION.take().is_none();
        let behind = fs::metadata(&receipt).unwrap();
        (
            reserved,
            opened,
            (behind.len(), behind.mtime(), behind.mtime_nsec()),
        )
    });
    remove(&state);
    assert_eq!(
        before.mtime_nsec(),
        i64::from(FRACTION),
        "premise: the file system keeps the seeded fraction of a second"
    );
    let full = io::Error::from_raw_os_error(libc::ENOSPC);
    let refused = format!("{} has no room for a first line: {full}", link.display());
    let stood = (before.len(), before.mtime(), before.mtime_nsec());
    assert_eq!(
        seen,
        [(true, Err(refused), stood), (true, Ok(()), stood)],
        "(the open reached its reservation, the open's result, the receipt's length and modification time) \
         for a reservation that moved the time by a day and then failed with ENOSPC, and with EOPNOTSUPP"
    );
}

#[test]
fn an_append_behind_the_room_check_s_reservation_keeps_its_bytes_and_its_modification_time() {
    const EARLIER: &[u8] = b"the previous run's receipt lines\n";
    const APPENDED: &[u8] = b"a line another writer appended\n";
    let state = state("receipt-reserved-append");
    let receipt = state.join("receipt");
    fs::write(&receipt, EARLIER).unwrap();
    let earlier = std::time::SystemTime::UNIX_EPOCH + Duration::new(1_797_501_600, FRACTION);
    fs::File::options()
        .write(true)
        .open(&receipt)
        .unwrap()
        .set_modified(earlier)
        .unwrap();
    let before = fs::metadata(&receipt).unwrap();
    let link = state.join("link");
    std::os::unix::fs::symlink(&receipt, &link).unwrap();
    let appended = std::rc::Rc::new(std::cell::Cell::new(None));
    let (at, noted) = (receipt.clone(), appended.clone());
    BEHIND_RESERVATION.set(Some(Box::new(move |_: &File| {
        let mut other = fs::OpenOptions::new().append(true).open(&at).unwrap();
        other.write_all(APPENDED).unwrap();
        let written = other.metadata().unwrap();
        noted.set(Some((written.mtime(), written.mtime_nsec())));
        io::Error::from_raw_os_error(libc::EOPNOTSUPP)
    })));
    let opened = open(&link, &state).map(drop);
    let reserved = BEHIND_RESERVATION.take().is_none();
    let behind = fs::metadata(&receipt).unwrap();
    let held = read(&receipt);
    remove(&state);
    assert!(
        reserved,
        "premise: the other writer appended behind the check's reservation"
    );
    assert_ne!(
        appended.get(),
        Some((before.mtime(), before.mtime_nsec())),
        "premise: the append moved the modification time off the seeded one"
    );
    assert_eq!(opened, Ok(()));
    assert_eq!(
        (held, Some((behind.mtime(), behind.mtime_nsec()))),
        (Ok([EARLIER, APPENDED].concat()), appended.get()),
        "(the receipt's bytes, its modification time) behind an open whose room check another writer \
         appended behind: the standing bytes with the appended line, and the time of that append"
    );
}

#[test]
fn a_receipt_name_that_holds_another_file_behind_the_open_s_last_lookup_is_refused_and_both_keep_their_bytes()
 {
    const EARLIER: &[u8] = b"an earlier run's receipt\n";
    const OTHER: &[u8] = b"another file's bytes\n";
    let state = state("receipt-name-replaced");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let [receipt, aside, other] = ["receipt", "aside", "other"].map(|name| outside.join(name));
    fs::write(&receipt, EARLIER).unwrap();
    fs::write(&other, OTHER).unwrap();
    let (at, moved, put) = (receipt.clone(), aside.clone(), other.clone());
    BEHIND_RESOLVED.set(Some(Box::new(move || {
        fs::rename(&at, &moved).unwrap();
        fs::rename(&put, &at).unwrap();
    })));
    let refused = open_receipt(&receipt, &lock).map(drop);
    let replaced = BEHIND_RESOLVED.take().is_none();
    let left = (read(&aside), read(&receipt));
    drop(lock);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(
        replaced,
        "premise: the other file took the receipt's name behind the lookup of the canonical path"
    );
    assert_eq!(refused, Err(MOVED.to_owned()));
    assert_eq!(
        left,
        (Ok(EARLIER.to_vec()), Ok(OTHER.to_vec())),
        "(the opened receipt under its new name, the file at the receipt's name)"
    );
}

const ACCESS_ACL: &std::ffi::CStr = c"system.posix_acl_access";

fn access_acl(path: &Path) -> Option<Vec<u8>> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut acl = vec![0; 1024];
    // SAFETY: `name` and the attribute's name are NUL-terminated strings and `acl` is writable for its length;
    // each outlives the call.
    let read = unsafe {
        libc::getxattr(
            name.as_ptr(),
            ACCESS_ACL.as_ptr(),
            acl.as_mut_ptr().cast(),
            acl.len(),
        )
    };
    acl.truncate(usize::try_from(read).ok()?);
    Some(acl)
}

fn set_access_acl(path: &Path, acl: &[u8]) -> io::Result<()> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` and the attribute's name are NUL-terminated strings and `acl` is readable for its length;
    // each outlives the call.
    let set = unsafe {
        libc::setxattr(
            name.as_ptr(),
            ACCESS_ACL.as_ptr(),
            acl.as_ptr().cast(),
            acl.len(),
            0,
        )
    };
    match set {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[test]
fn a_partial_file_and_its_published_receipt_hold_the_access_acl_of_the_receipt_that_stood_and_no_other()
 {
    use super::super::bound::Concluding;
    use super::super::inputs::{Given, InForce};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    const EARLIER: &[u8] = b"an earlier run's receipt\n";
    // SAFETY: `getegid` has no caller-side safety preconditions.
    let named = named_group(unsafe { libc::getegid() });
    let state = state("receipt-access-acl");
    let lock = Held::acquire(&state).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    let mut seen = Vec::new();
    for on_receipt in [true, false] {
        let outside = state.with_extension(if on_receipt { "listed" } else { "inheriting" });
        fs::create_dir(&outside).unwrap();
        let path = outside.join("receipt");
        fs::write(&path, EARLIER).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let set = match on_receipt {
            true => set_access_acl(&path, &named),
            false => default_acl(&outside, &named),
        };
        let held = set.is_ok().then(|| {
            let stood = access_acl(&path);
            let inputs = InForce::acceptance(Given {
                value: false,
                given: false,
            });
            let opened = Locked::under(&lock).open_receipt(&path, &inputs);
            let mut receipt = opened.unwrap();
            put(&mut receipt, b"the run line\n").unwrap();
            let partial = partial_of(&path);
            let running = (access_acl(&partial), mode(&partial));
            let concluded = receipt.conclude("the concluded line", Duration::from_secs(20));
            concluded.unwrap();
            drop(receipt);
            (stood, running, (access_acl(&path), mode(&path)))
        });
        fs::remove_dir_all(&outside).unwrap();
        seen.push((on_receipt, set.map_err(|error| error.raw_os_error()), held));
    }
    drop(lock);
    remove(&state);
    if (seen.iter()).any(|(_, set, _)| *set == Err(Some(libc::EOPNOTSUPP))) {
        not_run("the scratch file system refuses an ACL");
        return;
    }
    for (on_receipt, set, held) in seen {
        let (stood, running, published) = held.unwrap_or_else(|| panic!("the ACL's set: {set:?}"));
        assert_eq!(
            stood.is_some(),
            on_receipt,
            "premise: the receipt holds an access ACL where the row set one on it, and none where the row set \
             its directory's default ACL behind the receipt's create"
        );
        assert_eq!(
            (running, published),
            ((stood.clone(), 0o640), (stood, 0o640)),
            "on_receipt={on_receipt}: ((the partial file's ACL, its mode), (the published receipt's ACL, its \
             mode))"
        );
    }
}

fn listed(directory: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn an_access_the_run_cannot_give_to_a_new_file_refuses_the_open_and_makes_no_partial_file() {
    use super::super::partial::UNGIVEN;
    let state = state("receipt-access-ungiven");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::write(&receipt, b"an earlier receipt").unwrap();
    let lock = Held::acquire(&state).unwrap();
    UNGIVEN.set(Some(libc::EPERM));
    let refused = open_receipt(&receipt, &lock).err();
    let given = UNGIVEN.take().is_none();
    let left = (read(&receipt), listed(&outside));
    drop(lock);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(
        given,
        "premise: the open gave the receipt's access to a file"
    );
    assert_eq!(
        refused,
        Some(format!(
            "receipt: {}: the run cannot give the receipt's owner, group, access ACL and permission bits to a \
             new file in its directory: Operation not permitted (os error 1)",
            receipt.display()
        ))
    );
    assert_eq!(
        left,
        (Ok(b"an earlier receipt".to_vec()), vec!["receipt".into()]),
        "(the receipt's bytes, the entries of its directory)"
    );
}

#[test]
fn a_receipt_directory_that_takes_no_new_file_refuses_the_open_on_a_line_that_names_that_cause() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    if unsafe { libc::geteuid() } == 0 {
        let _written = writeln!(
            std::io::stderr(),
            "not run: root makes a file in a directory of mode 0o555"
        );
        return;
    }
    let state = state("receipt-directory-unwritable");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::write(&receipt, b"an earlier receipt").unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let refused = open_receipt(&receipt, &lock).err();
    let left = (read(&receipt), listed(&outside));
    drop(lock);
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        refused,
        Some(format!(
            "receipt: {}: the run writes its lines to a new file in the receipt's directory and cannot make a \
             file there: Permission denied (os error 13)",
            receipt.display()
        ))
    );
    assert_eq!(
        left,
        (Ok(b"an earlier receipt".to_vec()), vec!["receipt".into()]),
        "(the receipt's bytes, the entries of its directory)"
    );
}

#[test]
fn a_standing_receipt_of_another_user_refuses_the_open_of_a_run_that_is_not_root() {
    use std::os::unix::fs::MetadataExt;
    let state = state("receipt-other-user");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::write(&receipt, b"an earlier receipt").unwrap();
    let owner = fs::metadata(&receipt).unwrap().uid();
    let other = owner.checked_add(1).unwrap();
    let lock = Held::acquire(&state).unwrap();
    AS_USER.set(Some(other));
    let refused = open_receipt(&receipt, &lock).err();
    let asked = AS_USER.take().is_none();
    AS_USER.set(Some(0));
    let as_root = open_receipt(&receipt, &lock).map(drop);
    let left = (read(&receipt), listed(&outside));
    drop(lock);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert!(asked, "premise: the open read the run's user");
    assert_eq!(
        refused,
        Some(format!(
            "receipt: {} belongs to user {owner}, and a run of user {other} cannot give that owner to the file \
             it publishes there: run as that user or as root, or name a receipt of this run's user",
            receipt.display()
        ))
    );
    assert_eq!(as_root, Ok(()), "the control: a run of user 0");
    assert_eq!(
        left,
        (Ok(b"an earlier receipt".to_vec()), vec!["receipt".into()]),
        "(the receipt's bytes, the entries of its directory)"
    );
}

fn mounted_open(state: &Path, receipt: &Path, other: &Path, note: &Path) -> i32 {
    use crate::bind::configfs_pin_tests::{mount_code, own_user_namespace};
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    if let Err(code) = mount_code(other, receipt, c"", libc::MS_BIND) {
        return code;
    }
    let Ok(lock) = Held::acquire(state) else {
        return NO_LOCK;
    };
    noted_open(receipt, &lock, note)
}

#[test]
fn a_receipt_that_is_a_mount_point_is_refused_at_the_open_and_both_files_keep_their_bytes() {
    run_body(
        "soak::receipt::tests::a_receipt_that_is_a_mount_point_is_refused_at_the_open_and_both_files_keep_their_bytes",
        MOUNT_DEADLINE,
        || {
            const EARLIER: &[u8] = b"an earlier receipt";
            const MOUNTED: &[u8] = b"the file mounted at the receipt's name";
            let until = Instant::now() + (MOUNT_DEADLINE - MOUNT_STOP);
            let state = state("receipt-mount-point");
            let outside = state.with_extension("receipts");
            fs::create_dir(&outside).unwrap();
            let [receipt, other, note] =
                ["receipt", "other", "note"].map(|name| outside.join(name));
            fs::write(&receipt, EARLIER).unwrap();
            fs::write(&other, MOUNTED).unwrap();
            let code = in_a_copy_by(until, || mounted_open(&state, &receipt, &other, &note));
            let refusal = fs::read_to_string(&note).ok();
            let kept = [&receipt, &other].map(|path| read(path));
            let entries = listed(&outside);
            fs::remove_dir_all(&outside).unwrap();
            remove(&state);
            if code == NO_MOUNT {
                return not_run("this host refuses a mount in a user and mount namespace");
            }
            assert_eq!(
                (code, refusal),
                (
                    REFUSED,
                    Some(format!(
                        "receipt: {} is a mount point: the run publishes a regular receipt by a rename over its \
                         name, and a rename over a mount point fails. Name a receipt that stands on its \
                         directory's mount",
                        receipt.display()
                    ))
                ),
                "(the copy's exit code, the refusal)"
            );
            assert_eq!(
                kept,
                [Ok(EARLIER.to_vec()), Ok(MOUNTED.to_vec())],
                "(the receipt under the mount, the mounted file)"
            );
            assert_eq!(
                entries,
                ["note", "other", "receipt"],
                "the refused open makes no partial file"
            );
        },
    );
}

fn pool_file(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let state = state(tag);
    let pool = crate::scratch::own_dir(state.parent().unwrap(), tag, 0o700);
    let arena = pool.join("arena");
    fs::write(&arena, [0xa5; 8192]).unwrap();
    (state, pool, arena)
}

fn refused_in_a_pool(
    path: &Path,
    state: &Path,
    arena: &Path,
) -> (Result<(), String>, bool, Vec<u8>) {
    use std::os::unix::fs::MetadataExt;
    let stood = fs::metadata(arena).unwrap().ino();
    POOLED.set(true);
    let opened = open(path, state).map(drop);
    POOLED.set(false);
    let kept = fs::metadata(arena).unwrap().ino() == stood;
    (opened, kept, fs::read(arena).unwrap())
}

fn pool_refusal(path: &Path) -> Result<(), String> {
    Err(format!(
        "KESTRIKE_SOAK_RECEIPT names a file of a hugepage pool: {} stands on hugetlbfs, where a run's \
         device memory is held",
        path.display()
    ))
}

#[test]
fn a_receipt_at_a_held_file_s_own_name_in_a_hugepage_pool_is_refused_and_the_file_stands_as_it_stood()
 {
    let (state, pool, arena) = pool_file("receipt-in-pool");
    let seen = refused_in_a_pool(&arena, &state, &arena);
    let names = (listed(&pool), records(&state));
    fs::remove_dir_all(&pool).unwrap();
    remove(&state);
    assert_eq!(
        (seen, names),
        (
            (pool_refusal(&arena), true, vec![0xa5; 8192]),
            (vec![OsString::from("arena")], 0)
        ),
        "((the refusal; whether the held file keeps its inode; its bytes); (the pool directory's names; \
         the state directory's records)). An open that goes on makes a partial receipt beside the held \
         file and renames it over that file at the run's end"
    );
}

#[test]
fn a_receipt_that_links_a_held_file_of_a_hugepage_pool_is_refused_and_the_file_stands_as_it_stood()
{
    let (state, pool, arena) = pool_file("receipt-links-pool");
    let outside = crate::scratch::own_dir(state.parent().unwrap(), "receipt-links-outside", 0o700);
    let link = outside.join("receipt");
    std::os::unix::fs::symlink(&arena, &link).unwrap();
    let seen = refused_in_a_pool(&link, &state, &arena);
    let names = (listed(&pool), listed(&outside), records(&state));
    fs::remove_dir_all(&pool).unwrap();
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        (seen, names),
        (
            (pool_refusal(&link), true, vec![0xa5; 8192]),
            (
                vec![OsString::from("arena")],
                vec![OsString::from("receipt")],
                0
            )
        ),
        "((the refusal; whether the held file keeps its inode; its bytes); (the pool directory's names; \
         the link's directory's names; the state directory's records)). An open that goes on takes the \
         run's lines in the held file, and the first of them empties it"
    );
}

#[test]
fn the_pool_s_test_of_a_receipt_reads_the_file_system_of_the_opened_file() {
    let state = state("receipt-pool-type");
    let plain = fs::File::open(&state).unwrap();
    assert!(
        !pooled(&plain).unwrap(),
        "a directory of the cases' file system"
    );
    let pool = Path::new("/dev/hugepages");
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mounted = mounts.lines().any(|line| {
        let mut fields = line.split(' ').skip(1);
        (fields.next(), fields.next()) == (pool.to_str(), Some("hugetlbfs"))
    });
    match (mounted, fs::File::open(pool)) {
        (true, Ok(held)) => assert!(pooled(&held).unwrap(), "{}", pool.display()),
        _ => crate::bind::fixture::not_run(
            "this host mounts no readable hugetlbfs at /dev/hugepages",
        ),
    }
    remove(&state);
}
