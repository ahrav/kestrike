use std::fs;
use std::os::fd::AsFd as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::paths::tests::Scratch;

fn scratch() -> (Scratch, PathBuf) {
    let scratch = Scratch::new("chaos-harness-files");
    let directory = scratch.0.clone();
    (scratch, directory)
}

fn fifo(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "mkfifo makes the FIFO"
    );
}

fn words<T: std::fmt::Debug, E: std::fmt::Display>(result: Result<T, E>) -> String {
    result.expect_err("the read is refused").to_string()
}

/// Runs `body` on a thread of its own and panics unless it returns within ten seconds. An open of a
/// FIFO that waits for a writer fails the case in place of hanging the test executable.
fn bounded<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || drop(sender.send(body())));
    let limit = std::time::Duration::from_secs(10);
    receiver
        .recv_timeout(limit)
        .expect("the call returns without a writer on the FIFO")
}

fn umask() -> u32 {
    let status = fs::read_to_string("/proc/self/status").expect("the status record");
    let line = status.lines().find_map(|line| line.strip_prefix("Umask:"));
    u32::from_str_radix(line.expect("the Umask line").trim(), 8).expect("an octal mask")
}

#[test]
fn open_regular_gives_none_for_no_entry_and_refuses_a_link_a_fifo_and_a_directory() {
    let (_scratch, directory) = scratch();
    let file = directory.join("file");
    fs::write(&file, b"held").expect("the file");
    assert!(
        open_regular(None, &file)
            .expect("a regular file opens")
            .is_some()
    );
    assert!(
        open_regular(None, &directory.join("absent"))
            .expect("no entry")
            .is_none()
    );
    let link = directory.join("link");
    symlink(&file, &link).expect("the link");
    let refused = words(open_regular(None, &link));
    assert!(
        refused.starts_with(&format!("cannot read {}: ", link.display())),
        "{refused}"
    );
    symlink("absent", directory.join("dangling")).expect("the link");
    let refused = words(open_regular(None, &directory.join("dangling")));
    assert!(
        refused.starts_with("cannot read "),
        "a dangling link is no absent file: {refused}"
    );
    let pipe = directory.join("fifo");
    fifo(&pipe);
    let opened = pipe.clone();
    assert_eq!(
        words(bounded(move || open_regular(None, &opened))),
        format!("{} is no regular file", pipe.display())
    );
    let refused = open_regular(None, &directory).expect_err("a directory");
    let shown = refused.shown().to_string();
    let number = shown.strip_prefix("IsADirectoryError: [Errno 21] Is a directory: ");
    assert!(
        number.is_some_and(|number| number.parse::<u32>().is_ok()),
        "the script's fdopen names the descriptor's number: {shown}"
    );
    let below = directory.join("file/below");
    let refused = words(open_regular(None, &below));
    assert!(
        refused.starts_with("cannot read "),
        "a file as a directory is no absent file: {refused}"
    );
}

#[test]
fn open_regular_opens_a_name_relative_to_a_held_directory() {
    let (_scratch, directory) = scratch();
    fs::create_dir(directory.join("held")).expect("the directory");
    fs::write(directory.join("held/name"), b"inside").expect("the file");
    fs::write(directory.join("name"), b"outside").expect("the file");
    let held = open_at(
        None,
        &directory.join("held"),
        libc::O_RDONLY | libc::O_DIRECTORY,
    )
    .expect("the directory opens");
    let mut file = open_regular(Some(held.as_fd()), Path::new("name"))
        .expect("the name opens")
        .expect("the name stands");
    let mut read = String::new();
    file.read_to_string(&mut read).expect("the file reads");
    assert_eq!(read, "inside");
    assert!(
        open_regular(Some(held.as_fd()), Path::new("absent"))
            .expect("no entry")
            .is_none()
    );
    let created = open_at(
        Some(held.as_fd()),
        Path::new("made"),
        libc::O_WRONLY | libc::O_CREAT,
    );
    assert_eq!(
        created.expect_err("a creating open").kind(),
        io::ErrorKind::InvalidInput
    );
    for flags in [
        libc::O_WRONLY | libc::O_CREAT,
        libc::O_RDWR | libc::O_TMPFILE,
    ] {
        let created = open_at(None, &directory.join("made"), flags);
        let kind = created.expect_err("a creating open by a path").kind();
        assert_eq!(kind, io::ErrorKind::InvalidInput);
    }
    assert!(!directory.join("made").exists() && !directory.join("held/made").exists());
    let truncating = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC;
    let refused = open_at(None, &directory.join("name"), truncating);
    assert_eq!(
        refused.expect_err("a creating open").kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        fs::read(directory.join("name")).expect("the file"),
        b"outside"
    );
}

#[test]
fn read_bounded_holds_the_bound_and_names_an_absent_file() {
    let (_scratch, directory) = scratch();
    let file = directory.join("file");
    fs::write(&file, b"12345678").expect("the file");
    assert_eq!(
        read_bounded(&file, 8).expect("a file at the bound"),
        b"12345678"
    );
    assert_eq!(
        words(read_bounded(&file, 7)),
        format!("{} holds more than 7 bytes", file.display())
    );
    let absent = directory.join("absent");
    assert_eq!(
        words(read_bounded(&absent, 8)),
        format!("cannot read {}: it does not exist", absent.display())
    );
    let link = directory.join("link");
    symlink(&file, &link).expect("the link");
    assert!(words(read_bounded(&link, 8)).starts_with("cannot read "));
}

#[test]
fn read_json_names_the_class_and_the_words_of_a_parse_error() {
    let (_scratch, directory) = scratch();
    let file = directory.join("record.json");
    fs::write(&file, br#"{"a": 1, "b": [true]}"#).expect("the file");
    let value = read_json(&file, 1 << 10).expect("a JSON document");
    assert_eq!(crate::json::text(&value), r#"{"a":1,"b":[true]}"#);
    fs::write(&file, br#"{"twice": 1, "twice": 2}"#).expect("the file");
    assert_eq!(
        words(read_json(&file, 1 << 10)),
        format!(
            "cannot read {}: ValueError: the member 'twice' stands twice in one object",
            file.display()
        )
    );
    fs::write(&file, b"{").expect("the file");
    let refused = words(read_json(&file, 1 << 10));
    assert!(refused.starts_with(&format!(
        "cannot read {}: JSONDecodeError: ",
        file.display()
    )));
    fs::write(&file, b"\xff").expect("the file");
    let refused = words(read_json(&file, 1 << 10));
    assert!(refused.starts_with(&format!(
        "cannot read {}: UnicodeDecodeError: ",
        file.display()
    )));
}

#[test]
fn sha256_hashes_a_regular_file_past_one_block_and_refuses_every_other_entry() {
    let (_scratch, directory) = scratch();
    let file = directory.join("file");
    let bytes = vec![b'k'; (1 << 20) + 17];
    fs::write(&file, &bytes).expect("the file");
    assert_eq!(
        sha256(&file).expect("a regular file"),
        crate::python::hexdigest(&bytes)
    );
    let absent = directory.join("absent");
    assert_eq!(
        words(sha256(&absent)),
        format!("cannot read {}: it does not exist", absent.display())
    );
    let link = directory.join("link");
    symlink(&file, &link).expect("the link");
    assert!(words(sha256(&link)).starts_with("cannot read "));
    let refused = words(sha256(&directory));
    let head = format!(
        "cannot read {}: [Errno 21] Is a directory: ",
        directory.display()
    );
    assert!(refused.starts_with(&head), "{refused}");
}

#[test]
fn hashed_copies_the_bytes_it_hashes() {
    let (_scratch, directory) = scratch();
    let bytes = vec![b'c'; (1 << 20) + 5];
    fs::write(directory.join("source"), &bytes).expect("the file");
    let mut source = File::open(directory.join("source")).expect("the source");
    let mut copy = create_new(&directory.join("copy"), 0o700).expect("a new file");
    let digest = hashed(&mut source, Some(&mut copy)).expect("the copy");
    assert_eq!(digest, crate::python::hexdigest(&bytes));
    assert_eq!(fs::read(directory.join("copy")).expect("the copy"), bytes);
}

#[test]
fn create_new_and_write_new_leave_an_existing_entry_as_it_is() {
    let (_scratch, directory) = scratch();
    let file = directory.join("file");
    write_new(&file, "first\n").expect("a new file");
    let mode = fs::metadata(&file).expect("the file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o644 & !umask(), "the mode is 0644 less the umask");
    let taken = |path: &Path| {
        let error = write_new(path, "second\n").expect_err("an entry stands at the path");
        assert_eq!(
            error.to_string(),
            format!("[Errno 17] File exists: '{}'", path.display()),
            "{}",
            path.display()
        );
    };
    taken(&file);
    assert_eq!(fs::read(&file).expect("the file"), b"first\n");
    symlink(directory.join("target"), directory.join("dangling")).expect("the link");
    taken(&directory.join("dangling"));
    assert!(
        !directory.join("target").exists(),
        "the write followed the link"
    );
    fifo(&directory.join("fifo"));
    let pipe = directory.join("fifo");
    let error = bounded(move || write_new(&pipe, "second\n")).expect_err("a FIFO stands");
    let shown = error.shown().to_string();
    assert!(
        shown.starts_with("FileExistsError: [Errno 17] File exists: '"),
        "{shown}"
    );
    let log = create_new(&directory.join("log"), 0o600).expect("a new file");
    assert_eq!(
        log.metadata().expect("the log").permissions().mode() & 0o077,
        0
    );
}

#[test]
fn replace_file_swaps_the_whole_file_and_takes_the_place_of_a_stale_copy() {
    let (_scratch, directory) = scratch();
    let file = directory.join("run.json");
    replace_file(&file, "one\n").expect("the first version");
    let first = fs::metadata(&file).expect("the file").ino();
    symlink(directory.join("elsewhere"), directory.join(".run.json.new")).expect("a stale entry");
    replace_file(&file, "two\n").expect("the second version");
    assert_eq!(fs::read(&file).expect("the file"), b"two\n");
    assert_ne!(
        fs::metadata(&file).expect("the file").ino(),
        first,
        "a new file took the name"
    );
    assert!(
        !directory.join("elsewhere").exists(),
        "the write followed the stale link"
    );
    assert!(
        !directory.join(".run.json.new").exists(),
        "the new file was renamed"
    );
    fs::create_dir(directory.join(".run.json.new")).expect("a directory beside the file");
    replace_file(&file, "three\n").expect_err("a directory stands where the new file goes");
    assert_eq!(fs::read(&file).expect("the file"), b"two\n");
}

#[test]
fn replace_file_refuses_a_path_without_a_file_name_ahead_of_any_change() {
    let (_scratch, directory) = scratch();
    fs::create_dir(directory.join("below")).expect("the directory");
    let sentinel = directory.join("..new");
    fs::write(&sentinel, b"kept").expect("a file at the name an empty file name would give");
    for path in [
        directory.join("below/.."),
        PathBuf::from("/"),
        PathBuf::new(),
    ] {
        let refused = replace_file(&path, "text\n").expect_err("no file name");
        assert_eq!(
            refused.shown(),
            Fault::Os(io::ErrorKind::InvalidInput.into()).shown(),
            "{}",
            path.display()
        );
    }
    assert_eq!(fs::read(&sentinel).expect("the sentinel"), b"kept");
}

#[test]
fn text_of_gives_the_last_2000_code_points_of_the_last_8000_bytes() {
    let (_scratch, directory) = scratch();
    let file = directory.join("capture");
    assert_eq!(text_of(&file), "unreadable: no capture file");
    fs::write(&file, "short\n").expect("the file");
    assert_eq!(text_of(&file), "short\n");
    let long = format!("{}{}", "a".repeat(7000), "b".repeat(1500));
    fs::write(&file, &long).expect("the file");
    assert_eq!(
        text_of(&file),
        format!("{}{}", "a".repeat(500), "b".repeat(1500)).as_str()
    );
    let wide = format!("{}{}", "x".repeat(4001), "\u{e9}".repeat(3999));
    fs::write(&file, &wide).expect("the file");
    let tail = text_of(&file);
    assert_eq!(tail.code_points().count(), 2000);
    assert_eq!(tail, "\u{e9}".repeat(2000).as_str());
    let cut = format!("{}{}", "\u{e9}".repeat(4001), "z".repeat(1999));
    fs::write(&file, &cut).expect("the file");
    let tail = text_of(&file).to_string();
    assert_eq!(tail.chars().count(), 2000);
    assert!(tail.starts_with('\u{e9}') && tail.ends_with('z'), "{tail}");
    fs::write(&file, b"ok \xff\xfe end").expect("the file");
    assert_eq!(text_of(&file), "ok \u{fffd}\u{fffd} end");
    fifo(&directory.join("fifo"));
    let pipe = directory.join("fifo");
    let opened = pipe.clone();
    assert_eq!(
        bounded(move || text_of(&opened)),
        format!("unreadable: {} is no regular file", pipe.display()).as_str()
    );
}

#[test]
fn text_of_reads_the_tail_of_a_file_far_larger_than_memory_holds() {
    let (_scratch, directory) = scratch();
    let file = directory.join("sparse");
    let sparse = File::create(&file).expect("the file");
    match sparse.set_len(1 << 40) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::EFBIG) => return,
        Err(error) => panic!("a sparse file of 1 TiB: {error}"),
    }
    let tail = bounded(move || text_of(&file));
    assert_eq!(tail, "\0".repeat(2000).as_str());
}
