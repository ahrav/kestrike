use std::fs::{OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};

use super::binding::{RecordStep, SCRIPT, Script, Scripted, spawn_quiet};
use super::ledger::{
    BARE, BOUNDS, Book, Bounds, CHANGED, FAILED_SYNCS, FAULT, Fault, Header, LEDGER, LEFT, LINKED,
    LOOKED, Ledger, MAX_LEDGER, MEMORY, MOVED, RENAMED, REPAIR_SYNCS, REREAD, RESIZED, SCANNED,
    TAKEN, Unread, WRITTEN, lock_refusal, refusal, streamed,
};
use super::ops::Op;
use super::owner_tests::{Scratch, scripted};
use super::rules_tests::SEED;

const SESSION: u64 = (3 << 32) + 2;

fn header() -> Header {
    Header::new("made-run-1", 4, SEED, 12)
}

fn steps_of<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    run: impl FnOnce() -> T,
) -> (T, Vec<RecordStep>) {
    let (result, reached) = scripted(outcomes, Box::new(|_| {}), run);
    (result, reached.into_iter().map(|(step, _)| step).collect())
}

fn listed(dir: &std::path::Path) -> Vec<std::ffi::OsString> {
    (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect()
}

fn named_alone(dir: &std::path::Path, unterminated: &str) {
    assert_eq!(listed(dir), ["ledger"], "the ledger's name stands alone");
    let path = dir.join(LEDGER);
    assert_eq!(std::fs::metadata(&path).unwrap().nlink(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), unterminated);
}

/// `thread_reads` returns the bytes the kernel credits to the calling thread's `rchar` counter, including reads served from cache.
pub(crate) fn thread_reads() -> u64 {
    let io = std::fs::read_to_string("/proc/thread-self/io")
        .expect("the kernel's per-thread I/O accounting, which the read-volume cases observe");
    let rchar = io.lines().find_map(|line| line.strip_prefix("rchar: "));
    let rchar = rchar.expect("an rchar line in /proc/thread-self/io");
    rchar.parse().expect("a decimal rchar count")
}

#[test]
fn a_ledger_with_no_line_feed_is_refused_and_left_as_it_stands() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let own = serde_json::to_string(&header()).unwrap();
    let foreign = serde_json::to_string(&Header::new("made-run-2", 4, SEED, 12)).unwrap();
    for standing in [String::new(), own[..9].to_owned(), own, foreign] {
        std::fs::write(&path, &standing).unwrap();
        let refused = Book::open(dir, &header()).err().unwrap();
        assert!(refused.contains("no header line"), "{refused}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), standing);
    }
}

#[test]
fn a_create_publishes_its_whole_header_under_the_name_alone() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let unterminated = serde_json::to_string(&header()).unwrap();
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let (at, saw) = (dir.to_path_buf(), seen.clone());
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync {
            named_alone(&at, &unterminated);
            saw.set(true);
        }
    });
    let (book, reached) = scripted(vec![], observe, || Book::create(dir, &header()).unwrap());
    assert!(seen.get(), "the directory sync was observed");
    let steps: Vec<_> = reached.into_iter().map(|(step, _)| step).collect();
    assert_eq!(
        steps,
        [RecordStep::DirectoryOpen, RecordStep::DirectorySync]
    );
    let names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["ledger"]);
    assert_eq!(
        std::fs::read_to_string(dir.join(LEDGER)).unwrap(),
        "{\"form\":1,\"run\":\"made-run-1\",\"cycle\":4,\"seed\":11,\"keys\":12}\n"
    );
    let refused = Book::open(dir, &header()).err().unwrap();
    assert_eq!(refused, "the ledger has another writer");
    drop(book);
    let refused = Book::create(dir, &header()).err().unwrap();
    assert!(refused.contains("AlreadyExists"), "{refused}");
    let names = std::fs::read_dir(dir).unwrap().count();
    assert_eq!(names, 1, "a refused create leaves no staged name");
}

#[test]
fn an_open_syncs_the_directory_before_it_returns_a_book() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    drop(Book::create(dir, &header()).unwrap());
    let (opened, steps) = steps_of(vec![], || Book::open(dir, &header()));
    assert!(opened.unwrap().is_some());
    assert_eq!(
        steps,
        [RecordStep::DirectoryOpen, RecordStep::DirectorySync]
    );
    let scripted = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (opened, _) = steps_of(scripted, || Book::open(dir, &header()));
    assert!(opened.err().unwrap().contains("the ledger:"));
}

#[test]
fn a_create_whose_directory_sync_fails_leaves_its_name_with_no_line_feed_and_a_retry_fails() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let unterminated = serde_json::to_string(&header()).unwrap();
    let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let unlinked = (RecordStep::Unlink, Scripted::Errno(libc::EIO));
    SCRIPT.set(Some(Script {
        outcomes: vec![unsynced, unlinked],
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let created = Book::create(dir, &header());
    let script = SCRIPT.take().unwrap();
    let refused = created.map(drop).unwrap_err();
    assert_eq!(
        script.reached,
        [
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, Some(unsynced.1))
        ],
        "one directory sync, no unlink and no second directory open"
    );
    assert_eq!(script.outcomes, [unlinked], "the scripted unlink stays");
    assert_eq!(refused, format!("the ledger: InputOutputError; {LEFT}"));
    assert!(!refused.contains("its removal is unproven"), "{refused}");
    named_alone(dir, &unterminated);
    for _ in 0..2 {
        let refused = Book::open(dir, &header()).err().unwrap();
        assert!(refused.contains("no header line"), "{refused}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), unterminated);
    }
    let (created, steps) = steps_of(vec![], || Book::create(dir, &header()));
    let refused = created.map(drop).unwrap_err();
    assert!(refused.contains("AlreadyExists"), "{refused}");
    assert!(steps.is_empty(), "the retry ends at the taken name");
    named_alone(dir, &unterminated);
}

#[test]
fn a_second_book_is_refused_while_one_holds_the_ledger() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let mut first = Book::create(dir, &header()).unwrap();
    first.append(Op::Fill, 3, 1, SESSION).unwrap();
    let acknowledged = std::fs::read(&path).unwrap();
    for _ in 0..2 {
        let refused = Book::open(dir, &header()).err().unwrap();
        assert_eq!(refused, "the ledger has another writer");
        assert_eq!(std::fs::read(&path).unwrap(), acknowledged);
    }
    assert_eq!(first.append(Op::Invalidate, 3, 1, SESSION).unwrap().seq, 1);
    drop(first);
    let (ledger, _held) = Book::open(dir, &header()).unwrap().unwrap();
    let seqs: Vec<_> = ledger
        .lines
        .iter()
        .map(|line| (line.seq, line.op))
        .collect();
    assert_eq!(seqs, [(0, Op::Fill), (1, Op::Invalidate)]);
    assert_eq!(
        Book::open(dir, &header()).err().unwrap(),
        "the ledger has another writer"
    );
    let failed = lock_refusal(TryLockError::Error(io::ErrorKind::Unsupported.into()));
    assert_eq!(failed, "the ledger's lock: Unsupported");
}

#[test]
fn an_append_past_the_size_cap_is_refused_ahead_of_any_write() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let path = scratch.path().join(LEDGER);
    let file = || {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap()
    };
    let mut book = Book::unlocked(file(), &path, 12, MAX_LEDGER - 10);
    let refused = book.append(Op::Fill, 3, 1, SESSION).unwrap_err();
    assert!(refused.contains("past its size"), "{refused}");
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    file().set_len(MAX_LEDGER - 100).unwrap();
    let mut book = Book::unlocked(file(), &path, 12, MAX_LEDGER - 100);
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
    assert!(
        book.append(Op::Fill, 3, 1, SESSION)
            .unwrap_err()
            .contains("past its size")
    );
}

#[test]
fn an_open_refuses_an_expected_header_of_another_form_ahead_of_the_file() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let foreign = Header {
        form: 2,
        ..header()
    };
    assert!(Book::open(dir, &foreign).is_err(), "an absent ledger too");
    drop(Book::create(dir, &header()).unwrap());
    let path = dir.join(LEDGER);
    let torn = format!("{}{{\"seq\"", std::fs::read_to_string(&path).unwrap());
    std::fs::write(&path, &torn).unwrap();
    assert!(Book::open(dir, &foreign).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), torn);
}

#[test]
fn an_append_behind_a_cut_tail_writes_its_exact_line_after_the_whole_lines() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 3, 1, SESSION).unwrap();
    drop(book);
    let whole = std::fs::read(&path).unwrap();
    let mut torn = whole.clone();
    torn.extend_from_slice(b"{\"seq\":1,\xff\xfe");
    std::fs::write(&path, &torn).unwrap();
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), whole);
    assert_eq!(
        book.append(Op::Invalidate, 11, 2, SESSION + 2).unwrap().seq,
        1
    );
    drop(book);
    let line =
        "{\"seq\":1,\"op\":\"invalidate\",\"key\":11,\"version\":2,\"session\":12884901892}\n";
    assert_eq!(
        std::fs::read(&path).unwrap(),
        [whole, line.as_bytes().to_vec()].concat()
    );
}

#[test]
fn the_ledger_refuses_rows_of_another_shape_and_sessions_no_activation_issues() {
    let _quiet = spawn_quiet();
    let head = serde_json::to_string(&header()).unwrap() + "\n";
    let row = "{\"seq\":0,\"op\":\"fill\",\"key\":3,\"version\":1,\"session\":12884901890}";
    assert_eq!(
        Ledger::parse(&format!("{head}{row}\n"), None)
            .unwrap()
            .lines
            .len(),
        1
    );
    for refused in [
        format!("[1,\"made-run-1\",4,{SEED},12]\n"),
        format!("{head}[0,\"fill\",3,1,12884901890]\n"),
        format!("{head}{}\n", row.replace("12884901890", "0")),
        format!("{head}{}\n", row.replace("12884901890", "77")),
        format!(
            "{head}{}\n",
            row.replace("12884901890", "18446744069414584322")
        ),
    ] {
        assert!(Ledger::parse(&refused, None).is_err(), "{refused}");
    }
    let scratch = Scratch::new();
    let mut book = Book::create(scratch.path(), &header()).unwrap();
    for session in [0, 77, (u64::from(u32::MAX) << 32) + 2, SESSION + 1] {
        assert!(book.append(Op::Fill, 3, 1, session).is_err(), "{session}");
    }
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
}

#[test]
fn an_append_that_fits_the_cap_exactly_lands_and_one_byte_over_is_refused() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let path = scratch.path().join(LEDGER);
    let file = || {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap()
    };
    let line = super::ledger::Line {
        seq: 0,
        op: Op::Fill,
        key: 3,
        version: 1,
        session: SESSION,
    };
    let row = serde_json::to_string(&line).unwrap().len() as u64 + 1;
    let size = Err("the line would take the ledger past its size".to_owned());
    let mut over = Book::unlocked(file(), &path, 12, MAX_LEDGER - row + 1);
    assert_eq!(over.append(Op::Fill, 3, 1, SESSION), size);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"",
        "the refusal writes nothing"
    );
    assert_eq!(over.append(Op::Fill, 3, 1, SESSION), size);
    file().set_len(MAX_LEDGER - row).unwrap();
    let mut exact = Book::unlocked(file(), &path, 12, MAX_LEDGER - row);
    assert_eq!(exact.append(Op::Fill, 3, 1, SESSION).unwrap(), line);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_LEDGER);
}

#[test]
fn a_books_room_for_a_row_is_read_with_the_ledgers_bytes_unchanged() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let path = scratch.path().join(LEDGER);
    let file = || {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap()
    };
    let line = super::ledger::Line {
        seq: 0,
        op: Op::Fill,
        key: 3,
        version: 1,
        session: SESSION,
    };
    let row = serde_json::to_string(&line).unwrap().len() as u64 + 1;
    let size = "the line would take the ledger past its size";
    let short = Book::unlocked(file(), &path, 12, MAX_LEDGER - row + 1);
    assert_eq!(short.room(Op::Fill, 3, 1, SESSION), Err(size.to_owned()));
    assert_eq!(std::fs::read(&path).unwrap(), b"", "a book one byte short");
    file().set_len(MAX_LEDGER - row).unwrap();
    let ahead = planted(&path);
    let blocks = std::fs::metadata(&path).unwrap().blocks();
    let mut exact = Book::unlocked(file(), &path, 12, MAX_LEDGER - row);
    assert_eq!(exact.room(Op::Fill, 3, 1, SESSION), Ok(()));
    let unwritten = std::fs::metadata(&path).unwrap();
    assert_eq!(
        (
            unwritten.len(),
            unwritten.blocks(),
            unwritten.modified().unwrap()
        ),
        (MAX_LEDGER - row, blocks, ahead),
        "a book with exactly the room: the file keeps its length, its blocks and its modification time"
    );
    for (op, key, version) in [(Op::Get, 3, 1), (Op::Fill, 12, 1), (Op::Fill, 3, 0)] {
        let asked = exact.room(op, key, version, SESSION).unwrap_err();
        assert_eq!(exact.append(op, key, version, SESSION), Err(asked));
    }
    assert_eq!(exact.append(Op::Fill, 3, 1, SESSION).unwrap(), line);
    assert_eq!(exact.room(Op::Fill, 3, 1, SESSION), Err(size.to_owned()));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_LEDGER);

    file().set_len(row).unwrap();
    let mut roomy = Book::unlocked(file(), &path, 12, row);
    assert_eq!(roomy.append(Op::Fill, 4, 1, SESSION + 2).unwrap().seq, 0);
    assert_eq!(roomy.room(Op::Fill, 5, 1, SESSION + 2), Ok(()));
    let lower = roomy.room(Op::Fill, 5, 1, SESSION).unwrap_err();
    assert!(
        lower.contains("session below"),
        "an activated session below the last row's, in a book with room: {lower}"
    );
    assert_eq!(roomy.append(Op::Fill, 5, 1, SESSION), Err(lower));
}

#[test]
fn the_states_a_killed_create_leaves_read_as_no_ledger_a_refused_one_or_its_whole_header() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let bytes = serde_json::to_string(&header()).unwrap();
    let staged = dir.join(format!("{LEDGER}.1.2.staged"));
    std::fs::write(&staged, &bytes).unwrap();
    assert!(
        Book::open(dir, &header()).unwrap().is_none(),
        "the staged name alone"
    );
    std::fs::hard_link(&staged, &path).unwrap();
    let refused = Book::open(dir, &header()).err().unwrap();
    assert!(refused.contains("no header line"), "{refused}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    std::fs::remove_file(&staged).unwrap();
    std::fs::write(&path, format!("{bytes}\n")).unwrap();
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    assert!(ledger.lines.is_empty(), "the header with its line feed");
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
}

#[test]
fn an_open_refuses_a_directory_an_oversized_file_and_bytes_of_no_utf8_and_leaves_each() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    std::fs::create_dir(&path).unwrap();
    assert!(Book::open(dir, &header()).is_err(), "a directory");
    std::fs::remove_dir(&path).unwrap();
    let big = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    big.set_len(MAX_LEDGER + 1).unwrap();
    drop(big);
    let refused = Book::open(dir, &header()).err().unwrap();
    assert!(refused.contains("size"), "{refused}");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_LEDGER + 1);
    let mut bytes = format!("{}\n", serde_json::to_string(&header()).unwrap()).into_bytes();
    bytes.extend_from_slice(b"{\"seq\":0,\xff}\n");
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(
        Book::open(dir, &header()).map(drop).unwrap_err(),
        "the ledger's lines are no UTF-8 text",
        "a byte of no UTF-8"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn a_second_open_leaves_a_torn_tail_the_first_writer_holds() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let torn = format!("{}\n{{\"seq\":0", serde_json::to_string(&header()).unwrap());
    std::fs::write(&path, &torn).unwrap();
    let holder = OpenOptions::new().read(true).open(&path).unwrap();
    holder.try_lock().unwrap();
    let refused = Book::open(dir, &header()).err().unwrap();
    assert!(refused.contains("another writer"), "{refused}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), torn);
}

#[test]
fn a_row_whose_data_sync_fails_is_cut_back_and_the_next_open_reads_the_synced_rows() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 0, 1, SESSION).unwrap();
    let synced = std::fs::read(dir.join(LEDGER)).unwrap();
    FAILED_SYNCS.set(1);
    let failed = book.append(Op::Fill, 1, 1, SESSION).unwrap_err();
    assert_eq!(FAILED_SYNCS.get(), 0);
    assert_eq!(failed, "the ledger: InputOutputError");
    assert_eq!(std::fs::read(dir.join(LEDGER)).unwrap(), synced);
    assert!(book.append(Op::Fill, 1, 1, SESSION).is_err());
    assert_eq!(
        book.room(Op::Fill, 1, 1, SESSION),
        Err("the ledger's earlier write or sync failed".to_owned()),
        "a book whose sync failed has no room"
    );
    drop(book);
    let (ledger, _) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!((ledger.lines[0].key, ledger.lines[0].version), (0, 1));
}

#[test]
fn an_append_under_a_session_below_the_last_rows_is_refused_ahead_of_any_write() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (later, last) = (SESSION + 2, SESSION + 4);
    let mut book = Book::create(dir, &header()).unwrap();
    assert_eq!(book.append(Op::Fill, 0, 1, later).unwrap().seq, 0);
    let standing = std::fs::read(&path).unwrap();
    let refused = book.append(Op::Fill, 1, 1, SESSION).unwrap_err();
    assert!(refused.contains("session below"), "{refused}");
    assert_eq!(std::fs::read(&path).unwrap(), standing);
    assert_eq!(
        book.append(Op::Fill, 1, 1, later).unwrap().seq,
        1,
        "the refusal leaves the book whole, and an equal session lands"
    );
    assert_eq!(book.append(Op::Fill, 2, 1, last).unwrap().seq, 2);
    drop(book);

    let standing = std::fs::read(&path).unwrap();
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 3);
    let refused = book.append(Op::Fill, 3, 1, later).unwrap_err();
    assert!(
        refused.contains("session below"),
        "a reopened book holds its last row's session, above its first row's: {refused}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), standing);
    assert_eq!(book.append(Op::Fill, 3, 1, last).unwrap().seq, 3);
    drop(book);
    let (ledger, _) = Book::open(dir, &header()).unwrap().unwrap();
    let sessions: Vec<u64> = ledger.lines.iter().map(|line| line.session).collect();
    assert_eq!(sessions, [later, later, last, last]);
}

#[test]
fn a_reopen_refuses_whole_rows_whose_sessions_fall_and_leaves_the_torn_tail() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let row = |seq: u64, session: u64| {
        let line = super::ledger::Line {
            seq,
            op: Op::Fill,
            key: seq,
            version: 1,
            session,
        };
        format!("{}\n", serde_json::to_string(&line).unwrap())
    };
    let head = format!("{}\n", serde_json::to_string(&header()).unwrap());
    let fallen = format!(
        "{head}{}{}{{\"seq\":2",
        row(0, SESSION + 4),
        row(1, SESSION)
    );
    std::fs::write(&path, &fallen).unwrap();
    let refused = Book::open(dir, &header()).map(drop).unwrap_err();
    assert!(refused.contains("the ledger's line 1"), "{refused}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), fallen);
    assert!(Ledger::parse(&fallen, None).is_err());

    let level = format!("{head}{}{}{{\"seq\":2", row(0, SESSION), row(1, SESSION));
    std::fs::write(&path, &level).unwrap();
    let (ledger, book) = Book::open(dir, &header()).unwrap().unwrap();
    drop(book);
    assert_eq!(ledger.lines.len(), 2, "equal sessions parse");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        level[..level.len() - 8],
        "the torn tail is cut behind an admitted reopen"
    );
}

fn planted(path: &std::path::Path) -> std::time::SystemTime {
    let planted = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(planted).unwrap();
    planted
}

fn reopened_behind_a_written_last_row(dir: &std::path::Path, rows: usize) {
    let path = dir.join(LEDGER);
    let standing = std::fs::read(&path).unwrap();
    assert_eq!(
        standing.iter().filter(|byte| **byte == b'\n').count(),
        rows + 1,
        "the row whose sync failed stands whole"
    );
    let planted = planted(&path);
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert!(
        modified > planted,
        "open writes the last row again ahead of its sync"
    );
    assert_eq!(std::fs::read(&path).unwrap(), standing);
    assert_eq!(ledger.lines.len(), rows);
    assert_eq!(
        book.append(Op::Invalidate, 0, 1, SESSION).unwrap().seq,
        rows as u64
    );
}

#[test]
fn a_whole_row_whose_sync_and_cut_back_fail_is_written_again_by_the_next_open_ahead_of_its_sync() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 0, 1, SESSION).unwrap();
    FAILED_SYNCS.set(1);
    FAULT.set(Some(Fault::Cut));
    let failed = book.append(Op::Fill, 1, 1, SESSION).unwrap_err();
    assert_eq!((FAILED_SYNCS.get(), FAULT.get()), (0, None));
    assert!(failed.contains("the cut back failed"), "{failed}");
    drop(book);
    reopened_behind_a_written_last_row(dir, 2);
}

#[test]
fn a_whole_row_whose_writer_ends_at_its_failed_sync_is_written_again_by_the_next_open() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 0, 1, SESSION).unwrap();
    FAILED_SYNCS.set(1);
    FAULT.set(Some(Fault::End));
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        book.append(Op::Fill, 1, 1, SESSION)
    }));
    assert!(ended.is_err(), "the writer ends ahead of its cut back");
    assert_eq!((FAILED_SYNCS.get(), FAULT.get()), (0, None));
    reopened_behind_a_written_last_row(dir, 2);
}

#[test]
fn a_create_names_its_file_once_and_the_state_directory_holds_no_other_name_at_any_step() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let unterminated = serde_json::to_string(&header()).unwrap();
    FAULT.set(Some(Fault::Settle));
    WRITTEN.set(Some(Box::new(|| {})));
    let (created, steps) = steps_of(vec![], || Book::create(dir, &header()));
    assert_eq!(FAULT.get(), None, "the create reached its header sync");
    let refused = created.map(drop).unwrap_err();
    assert_eq!(refused, "the ledger: InputOutputError");
    assert!(
        WRITTEN.take().is_some(),
        "the create ends ahead of its link"
    );
    assert!(listed(dir).is_empty(), "a failed header sync names nothing");
    assert!(steps.is_empty(), "no directory sync: {steps:?}");
    REPAIR_SYNCS.set(0);
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let (at, saw) = (dir.to_path_buf(), seen.clone());
    let written: Box<dyn FnOnce()> = Box::new(move || {
        assert!(listed(&at).is_empty(), "no name ahead of the link");
        assert_eq!(REPAIR_SYNCS.get(), 1, "the header sync precedes the link");
        saw.set(saw.get() + 1);
    });
    WRITTEN.set(Some(written));
    let (at, saw) = (dir.to_path_buf(), seen.clone());
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync {
            named_alone(&at, &unterminated);
            saw.set(saw.get() + 1);
        }
    });
    let (book, _) = scripted(vec![], observe, || Book::create(dir, &header()).unwrap());
    assert!(WRITTEN.take().is_none(), "the create ran the look");
    assert_eq!(seen.get(), 2, "ahead of the link and at the directory sync");
    assert_eq!(listed(dir), ["ledger"]);
    drop(book);
    assert_eq!(listed(dir), ["ledger"]);
}

pub(crate) struct Metered<R>(pub(crate) R, pub(crate) std::rc::Rc<std::cell::Cell<usize>>);

impl<R: io::Read> io::Read for Metered<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.0.read(buffer)?;
        self.1.set(self.1.get() + read);
        Ok(read)
    }
}

pub(crate) fn behind_a_bad_row(own: &Header) -> (Vec<u8>, usize) {
    let row = |seq: u64| {
        let line = super::ledger::Line {
            seq,
            op: Op::Fill,
            key: 3,
            version: 1,
            session: SESSION,
        };
        format!("{}\n", serde_json::to_string(&line).unwrap())
    };
    let mut bytes = format!("{}\n{}", serde_json::json!(own), row(7)).into_bytes();
    let ahead = bytes.len();
    while bytes.len() < ahead + (1 << 20) {
        bytes.extend_from_slice(row(1).as_bytes());
    }
    (bytes, ahead)
}

fn linked_beside(scratch: &Scratch) -> std::path::PathBuf {
    let saved = scratch.path().join("saved");
    std::fs::create_dir(&saved).unwrap();
    saved.join("ledger-copy")
}

#[test]
fn an_open_refuses_a_torn_ledger_with_a_second_name_and_leaves_both_names_bytes() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let mut book = Book::create(&dir, &header()).unwrap();
    book.append(Op::Fill, 3, 1, SESSION).unwrap();
    drop(book);
    let whole = std::fs::read(&path).unwrap();
    let mut torn = whole.clone();
    torn.extend_from_slice(b"{\"seq\":1,");
    let alias = linked_beside(&scratch);
    std::fs::hard_link(&path, &alias).unwrap();
    let third = alias.with_file_name("ledger-copy-2");
    for (standing, names) in [(torn.clone(), 2), (whole, 2), (torn, 3)] {
        if names == 3 {
            std::fs::hard_link(&path, &third).unwrap();
        }
        std::fs::write(&path, &standing).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().nlink(), names);
        let planted = planted(&path);
        REPAIR_SYNCS.set(0);
        let (opened, steps) = steps_of(vec![], || Book::open(&dir, &header()).map(drop));
        assert_eq!(
            std::fs::read(&alias).unwrap(),
            standing,
            "the alias's bytes"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            standing,
            "the ledger's bytes"
        );
        assert_eq!(opened, Err(LINKED.to_owned()), "a ledger of {names} names");
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(modified, planted, "the refusal comes ahead of the rewrite");
        assert_eq!(
            REPAIR_SYNCS.get(),
            0,
            "the refusal comes ahead of the file sync"
        );
        assert!(
            steps.is_empty(),
            "the refusal comes ahead of the directory sync: {steps:?}"
        );
    }
    std::fs::remove_file(&alias).unwrap();
    std::fs::remove_file(&third).unwrap();
    let planted = planted(&path);
    let (opened, steps) = steps_of(vec![], || Book::open(&dir, &header()).map(drop));
    assert_eq!(opened, Ok(()), "the one-link control");
    assert!(std::fs::metadata(&path).unwrap().modified().unwrap() > planted);
    assert_eq!(REPAIR_SYNCS.get(), 1, "the control's file sync is observed");
    assert!(steps.contains(&RecordStep::DirectorySync));
}

#[test]
fn an_alias_linked_under_a_held_book_refuses_room_and_append_until_its_removal() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let mut book = Book::create(&dir, &header()).unwrap();
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
    let standing = std::fs::read(&path).unwrap();
    let alias = linked_beside(&scratch);
    std::fs::hard_link(&path, &alias).unwrap();
    assert_eq!(book.room(Op::Fill, 4, 1, SESSION), Err(LINKED.to_owned()));
    assert_eq!(book.append(Op::Fill, 4, 1, SESSION), Err(LINKED.to_owned()));
    assert_eq!(std::fs::read(&path).unwrap(), standing);
    assert_eq!(std::fs::read(&alias).unwrap(), standing);
    let third = alias.with_file_name("ledger-copy-2");
    std::fs::hard_link(&path, &third).unwrap();
    let three = "a ledger of three names";
    assert_eq!(
        book.room(Op::Fill, 4, 1, SESSION),
        Err(LINKED.to_owned()),
        "{three}"
    );
    assert_eq!(
        book.append(Op::Fill, 4, 1, SESSION),
        Err(LINKED.to_owned()),
        "{three}"
    );
    std::fs::remove_file(&alias).unwrap();
    assert_eq!(
        book.append(Op::Fill, 4, 1, SESSION),
        Err(LINKED.to_owned()),
        "one alias of two stands"
    );
    assert_eq!(std::fs::read(&third).unwrap(), standing);
    std::fs::remove_file(&third).unwrap();
    assert_eq!(book.room(Op::Fill, 4, 1, SESSION), Ok(()));
    assert_eq!(
        book.append(Op::Fill, 4, 1, SESSION).unwrap().seq,
        1,
        "the refusal leaves the book usable"
    );
    let appended = std::fs::read(&path).unwrap();
    assert!(appended.starts_with(&standing) && appended.len() > standing.len());
    assert!(appended.ends_with(b"\"key\":4,\"version\":1,\"session\":12884901890}\n"));
    let mut held = OpenOptions::new().read(true).open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        book.append(Op::Fill, 5, 1, SESSION),
        Err(LINKED.to_owned()),
        "an inode whose last name was removed under the book"
    );
    let replacement = format!("{}\n", serde_json::to_string(&header()).unwrap());
    std::fs::write(&path, &replacement).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().nlink(), 1);
    assert_eq!(book.room(Op::Fill, 5, 1, SESSION), Err(LINKED.to_owned()));
    assert_eq!(
        book.append(Op::Fill, 5, 1, SESSION),
        Err(LINKED.to_owned()),
        "the count is the held descriptor's, never the path's"
    );
    let mut unnamed = Vec::new();
    io::Read::read_to_end(&mut held, &mut unnamed).unwrap();
    assert_eq!(unnamed, appended, "the refusal writes nothing");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement);
    drop(book);
    let (ledger, _) = Book::open(&dir, &header()).unwrap().unwrap();
    assert!(
        ledger.lines.is_empty(),
        "the replacement is a ledger of its own"
    );
}

#[test]
fn a_held_book_refuses_room_and_append_while_the_ledgers_name_holds_another_entry_or_none() {
    let _quiet = spawn_quiet();
    for takes in [
        "another file",
        "a symbolic link to the held file",
        "no entry",
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(LEDGER);
        let mut book = Book::create(&dir, &header()).unwrap();
        assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
        let standing = std::fs::read(&path).unwrap();
        let moved = linked_beside(&scratch);
        std::fs::rename(&path, &moved).unwrap();
        let replacement = format!("{}\n", serde_json::to_string(&header()).unwrap());
        match takes {
            "another file" => std::fs::write(&path, &replacement).unwrap(),
            "no entry" => {}
            _ => std::os::unix::fs::symlink(&moved, &path).unwrap(),
        }
        let held = std::fs::metadata(&moved).unwrap();
        assert_eq!(held.nlink(), 1, "{takes}: the held file keeps one name");
        assert_eq!(
            book.room(Op::Fill, 4, 1, SESSION),
            Err(RENAMED.to_owned()),
            "{takes}"
        );
        assert_eq!(
            book.append(Op::Fill, 4, 1, SESSION),
            Err(RENAMED.to_owned()),
            "{takes}"
        );
        assert_eq!(
            std::fs::read(&moved).unwrap(),
            standing,
            "{takes}: the refusal writes nothing through the held descriptor"
        );
        match takes {
            "another file" => assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement),
            "no entry" => assert!(listed(&dir).is_empty(), "no name is made"),
            _ => assert_eq!(std::fs::read_link(&path).unwrap(), moved),
        }
        std::fs::rename(&moved, &path).unwrap();
        assert_eq!(book.room(Op::Fill, 4, 1, SESSION), Ok(()), "{takes}");
        assert_eq!(
            book.append(Op::Fill, 4, 1, SESSION).unwrap().seq,
            1,
            "{takes}: the refusal leaves the book usable once its file holds the name again"
        );
        let appended = std::fs::read(&path).unwrap();
        assert!(appended.starts_with(&standing) && appended.len() > standing.len());
    }
}

#[test]
fn a_create_whose_ledger_gains_a_second_name_ahead_of_its_line_feed_leaves_the_header_unterminated()
{
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let alias = linked_beside(&scratch);
    let unterminated = serde_json::to_string(&header()).unwrap();
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let (at, from, to, bytes, saw) = (
        dir.clone(),
        path.clone(),
        alias.clone(),
        unterminated.clone(),
        seen.clone(),
    );
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && !to.exists() {
            named_alone(&at, &bytes);
            saw.set(true);
            std::fs::hard_link(&from, &to).unwrap();
        }
    });
    let (created, _) = scripted(vec![], observe, || Book::create(&dir, &header()));
    assert!(seen.get(), "the directory sync was observed");
    assert_eq!(created.map(drop).unwrap_err(), LINKED);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), unterminated);
    assert_eq!(std::fs::read_to_string(&alias).unwrap(), unterminated);
    let refused = Book::open(&dir, &header()).err().unwrap();
    assert!(refused.contains("no header line"), "{refused}");
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "no second name stands"
    );
}

#[test]
fn a_whole_one_link_ledger_beside_a_stale_staged_name_opens_repairs_its_tail_and_appends() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 3, 1, SESSION).unwrap();
    drop(book);
    let whole = std::fs::read(&path).unwrap();
    let staged = dir.join(format!("{LEDGER}.1.2.staged"));
    let stale = serde_json::to_string(&header()).unwrap();
    std::fs::write(&staged, &stale).unwrap();
    let mut torn = whole.clone();
    torn.extend_from_slice(b"{\"seq\":1");
    std::fs::write(&path, &torn).unwrap();
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), whole);
    assert_eq!(book.append(Op::Fill, 4, 1, SESSION).unwrap().seq, 1);
    assert_eq!(std::fs::read_to_string(&staged).unwrap(), stale);
}

#[test]
fn the_ledgers_reader_refuses_a_bad_row_behind_a_valid_header_within_two_rows_and_its_buffer() {
    let (bytes, ahead) = behind_a_bad_row(&header());
    let read = std::rc::Rc::new(std::cell::Cell::new(0));
    let rows = Metered(std::io::Cursor::new(bytes), read.clone());
    let mut row = Vec::new();
    let refused = streamed(
        io::BufReader::with_capacity(64, rows),
        Some(&header()),
        BOUNDS,
        &mut row,
    );
    match refused {
        Err(Unread::Row(why)) => assert!(why.contains("the ledger's line 0"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(read.get() <= ahead + 64, "{} bytes read", read.get());
}

#[test]
fn an_open_returns_the_first_bad_rows_refusal_ahead_of_bytes_of_no_utf8_behind_it() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (mut bytes, ahead) = behind_a_bad_row(&header());
    bytes.truncate(ahead);
    bytes.extend_from_slice(b"{\"seq\":1,\xff}\n");
    std::fs::write(&path, &bytes).unwrap();
    let refused = Book::open(dir, &header()).map(drop).unwrap_err();
    assert_eq!(
        refused,
        "the ledger's line 0: its seq, key, version or session"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn an_open_refuses_a_first_line_past_the_row_bound_with_no_line_feed_as_no_header_line() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let mut long = serde_json::to_string(&header()).unwrap().into_bytes();
    long.resize(BOUNDS.row + 1, b' ');
    std::fs::write(&path, &long).unwrap();
    let refused = Book::open(dir, &header()).map(drop).unwrap_err();
    assert_eq!(refused, "the ledger holds no header line");
    assert_eq!(std::fs::read(&path).unwrap(), long);
    let read = |bytes: &[u8]| streamed(bytes, Some(&header()), BOUNDS, &mut Vec::new()).map(drop);
    assert!(matches!(read(&long), Err(Unread::Header)));
    long.truncate(BOUNDS.row);
    match read(&long) {
        Err(Unread::Row(why)) => assert_eq!(why, "the ledger holds no header line"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_long_tail_of_no_utf8_and_no_line_feed_stays_within_the_row_bound_and_is_cut() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 3, 1, SESSION).unwrap();
    drop(book);
    let prefix = std::fs::read(&path).unwrap();
    let mut torn = prefix.clone();
    torn.resize(prefix.len() + 3 * BOUNDS.row, 0xff);
    let mut row = Vec::new();
    let blocks = io::BufReader::with_capacity(1000, &torn[..]);
    let read = streamed(blocks, Some(&header()), BOUNDS, &mut row).unwrap();
    assert!(
        row.capacity() <= BOUNDS.row,
        "{} bytes held",
        row.capacity()
    );
    assert_eq!(read.ledger.lines.len(), 1);
    assert_eq!(read.whole, prefix.len() as u64);
    let head = serde_json::to_string(&header()).unwrap().len() + 1;
    assert_eq!(
        read.last, head as u64,
        "the last whole row starts behind the header"
    );
    assert_eq!(read.taken, torn.len() as u64);
    std::fs::write(&path, &torn).unwrap();
    let (ledger, _) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), prefix);
}

#[test]
fn the_ledgers_reader_admits_a_row_at_its_bound_and_a_ledger_at_its_cap_and_refuses_one_byte_more()
{
    let head = serde_json::to_string(&header()).unwrap() + "\n";
    let row = |seq: u64| {
        let pad = " ".repeat(head.len());
        format!(
            "{{{pad}\"seq\":{seq},\"op\":\"fill\",\"key\":3,\"version\":1,\"session\":12884901890}}\n"
        )
    };
    let bytes = format!("{head}{}{}", row(0), row(1));
    let input = bytes.as_bytes();
    let read = |input: &[u8], bounds: Bounds| {
        let blocks = io::BufReader::with_capacity(16, input);
        streamed(blocks, Some(&header()), bounds, &mut Vec::new())
    };
    let at = Bounds {
        row: row(0).len(),
        cap: input.len() as u64,
        lines: 2,
    };
    assert_eq!(read(input, at).unwrap().ledger.lines.len(), 2);
    assert_eq!(read(input, at).unwrap().whole, input.len() as u64);
    let second = (head.len() + row(0).len()) as u64;
    assert_eq!(read(input, at).unwrap().last, second);
    let alone = Bounds {
        cap: head.len() as u64,
        ..at
    };
    let alone = read(head.as_bytes(), alone).unwrap();
    assert_eq!((alone.last, alone.whole), (0, head.len() as u64));
    for short in 1..=40 {
        let narrow = Bounds {
            row: row(0).len() - short,
            ..at
        };
        match read(input, narrow) {
            Err(Unread::Row(line)) => assert_eq!(
                line, "the ledger's line 0 is past a row's bound",
                "{short} bytes short"
            ),
            other => panic!("{short} bytes short: {other:?}"),
        }
    }
    let header_past = Bounds {
        row: head.len() - 1,
        ..at
    };
    assert!(matches!(read(input, header_past), Err(Unread::Header)));
    let short = Bounds {
        cap: input.len() as u64 - 1,
        ..at
    };
    assert!(matches!(read(input, short), Err(Unread::Cap)));
    match read(input, Bounds { lines: 1, ..at }) {
        Err(Unread::Row(why)) => assert_eq!(why, MEMORY),
        other => panic!("{other:?}"),
    }
    match read(input, Bounds { lines: 0, ..at }) {
        Err(Unread::Row(why)) => assert_eq!(why, MEMORY, "the reservation of an empty history"),
        other => panic!("{other:?}"),
    }

    let mut torn = input.to_vec();
    torn.extend_from_slice(&[0xff; 40]);
    let tail = Bounds {
        cap: torn.len() as u64,
        ..at
    };
    let kept = read(&torn, tail).unwrap();
    assert_eq!(
        (kept.whole, kept.taken),
        (input.len() as u64, torn.len() as u64)
    );
    assert_eq!(kept.last, second, "the torn tail is no whole row");
    let over = Bounds {
        cap: torn.len() as u64 - 1,
        ..at
    };
    assert!(
        matches!(read(&torn, over), Err(Unread::Cap)),
        "the tail counts against the cap"
    );
}

#[test]
fn an_open_refuses_a_last_row_that_changes_between_its_read_and_its_rewrite() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let head = format!("{}\n", serde_json::to_string(&header()).unwrap());
    let other = Header::new("made-run-2", 4, SEED, 12);
    let other = format!("{}\n", serde_json::to_string(&other).unwrap());
    let row = |key: u64| {
        let line = super::ledger::Line {
            seq: 0,
            op: Op::Fill,
            key,
            version: 1,
            session: SESSION,
        };
        format!("{}\n", serde_json::to_string(&line).unwrap())
    };
    let torn = format!("{head}{}{{\"seq\":1", row(3));
    let spaced = |row: &str| format!("{{ {}", &row[1..]);
    let moved = |row: &str| format!("{{{} \n", &row[1..row.len() - 1]);
    let spaced_torn = format!("{head}{}{{\"seq\":1", spaced(&row(3)));
    let cases = [
        (head.clone(), 0, other),
        (torn, head.len(), row(4)),
        (spaced(&head), 0, moved(&head)),
        (spaced_torn, head.len(), moved(&row(3))),
    ];
    for (standing, at, swapped) in cases {
        std::fs::write(&path, &standing).unwrap();
        let mut changed = standing.clone().into_bytes();
        changed[at..at + swapped.len()].copy_from_slice(swapped.as_bytes());
        let target = path.clone();
        let hook: Box<dyn FnOnce()> = Box::new(move || {
            let file = OpenOptions::new().write(true).open(&target).unwrap();
            file.write_all_at(swapped.as_bytes(), at as u64).unwrap();
            drop(file);
            planted(&target);
        });
        SCANNED.set(Some(hook));
        REPAIR_SYNCS.set(0);
        let refused = Book::open(dir, &header()).map(drop).unwrap_err();
        assert!(SCANNED.take().is_none(), "the open ran the change");
        assert_eq!(refused, CHANGED);
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let planted = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        assert_eq!(modified, planted, "no write behind the change");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            changed,
            "no cut and no rewrite"
        );
        assert_eq!(REPAIR_SYNCS.get(), 0);
    }
}

#[test]
fn an_open_whose_reread_of_the_last_row_fails_leaves_the_torn_ledger_as_it_stands() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 3, 1, SESSION).unwrap();
    drop(book);
    let whole = std::fs::read(&path).unwrap();
    let mut torn = whole.clone();
    torn.extend_from_slice(b"{\"seq\":1");
    std::fs::write(&path, &torn).unwrap();
    FAULT.set(Some(Fault::Reread));
    let refused = Book::open(dir, &header()).map(drop).unwrap_err();
    assert_eq!(FAULT.get(), None);
    assert_eq!(refused, "the ledger: InputOutputError");
    assert_eq!(std::fs::read(&path).unwrap(), torn, "the tail stands");
    let (ledger, _) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), whole);
}

#[test]
fn an_open_reads_a_bad_row_behind_a_valid_header_within_two_rows_and_one_read_block() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (bytes, ahead) = behind_a_bad_row(&header());
    std::fs::write(&path, &bytes).unwrap();
    let before = thread_reads();
    let refused = Book::open(dir, &header()).map(drop).unwrap_err();
    let read = thread_reads() - before;
    assert_eq!(
        refused,
        "the ledger's line 0: its seq, key, version or session"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let most = (ahead + 8 * 1024 + 1024) as u64;
    assert!(read <= most, "{read} bytes read of {}", bytes.len());
    assert!(
        read >= ahead as u64,
        "{read} bytes read, the meter missed the rows"
    );
}

#[test]
fn an_open_admits_a_row_at_the_row_bound_and_refuses_one_byte_more() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let head = serde_json::to_string(&header()).unwrap() + "\n";
    let padded = |len: usize| {
        let row = "\"seq\":0,\"op\":\"fill\",\"key\":3,\"version\":1,\"session\":12884901890}\n";
        format!("{{{}{row}", " ".repeat(len - row.len() - 1))
    };
    let bytes = format!("{head}{}", padded(BOUNDS.row));
    assert_eq!(bytes.len(), head.len() + BOUNDS.row);
    std::fs::write(&path, &bytes).unwrap();
    let (ledger, book) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    drop(book);
    let bytes = format!("{head}{}", padded(BOUNDS.row + 1));
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(
        Book::open(dir, &header()).map(drop).unwrap_err(),
        "the ledger's line 0 is past a row's bound"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
}

pub(crate) struct Faulty<R> {
    pub(crate) rows: R,
    pub(crate) reads: usize,
    pub(crate) kind: Option<io::ErrorKind>,
}

impl<R: io::Read> io::Read for Faulty<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.reads == 0
            && let Some(kind) = self.kind.take()
        {
            return Err(kind.into());
        }
        self.reads = self.reads.saturating_sub(1);
        self.rows.read(buffer)
    }
}

#[test]
fn the_ledgers_reader_retries_an_interrupted_read_and_returns_any_other_read_error() {
    let mut bytes = serde_json::to_string(&header()).unwrap() + "\n";
    for seq in 0..2 {
        let line = super::ledger::Line {
            seq,
            op: Op::Fill,
            key: 3,
            version: 1,
            session: SESSION,
        };
        bytes += &format!("{}\n", serde_json::to_string(&line).unwrap());
    }
    let read = |kind: Option<io::ErrorKind>| {
        let rows = Faulty {
            rows: bytes.as_bytes(),
            reads: 2,
            kind,
        };
        let blocks = io::BufReader::with_capacity(16, rows);
        streamed(blocks, Some(&header()), BOUNDS, &mut Vec::new())
    };
    let plain = read(None).unwrap();
    assert_eq!(plain.ledger.lines.len(), 2);
    let retried = read(Some(io::ErrorKind::Interrupted)).unwrap();
    assert_eq!(retried.ledger, plain.ledger);
    let offsets = |read: &super::ledger::Streamed| (read.taken, read.whole, read.last, read.digest);
    assert_eq!(offsets(&retried), offsets(&plain));
    match read(Some(io::ErrorKind::PermissionDenied)) {
        Err(Unread::Io(error)) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        other => panic!("{other:?}"),
    }
    for reads in 0..=bytes.len().div_ceil(16) {
        let rows = Faulty {
            rows: bytes.as_bytes(),
            reads,
            kind: Some(io::ErrorKind::PermissionDenied),
        };
        let blocks = io::BufReader::with_capacity(16, rows);
        match streamed(blocks, Some(&header()), BOUNDS, &mut Vec::new()) {
            Err(Unread::Io(error)) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
            other => panic!("an error behind {reads} reads of 16 bytes: {other:?}"),
        }
    }
    let eio = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(refusal(Unread::Io(eio)), "the ledger: InputOutputError");
    assert_eq!(refusal(Unread::Cap), "the ledger: FileTooLarge");
    assert_eq!(
        refusal(Unread::Text),
        "the ledger's lines are no UTF-8 text"
    );
    assert_eq!(refusal(Unread::Header), "the ledger holds no header line");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Read,
    FirstLookup,
    Rereads,
    LastLookup,
}

impl At {
    fn plant(self, hook: Box<dyn FnOnce()>) {
        match self {
            Self::Read => SCANNED.set(Some(hook)),
            Self::FirstLookup => LOOKED.set(Some(hook)),
            Self::Rereads => REREAD.set(Some(hook)),
            Self::LastLookup => REREAD.set(Some(Box::new(move || LOOKED.set(Some(hook))))),
        }
    }
}

fn torn_behind_one_row(dir: &std::path::Path) -> (Vec<u8>, Vec<u8>) {
    let path = dir.join(LEDGER);
    let mut book = Book::create(dir, &header()).unwrap();
    book.append(Op::Fill, 3, 1, SESSION).unwrap();
    drop(book);
    let whole = std::fs::read(&path).unwrap();
    let mut torn = whole.clone();
    torn.extend_from_slice(b"{\"seq\":1,");
    std::fs::write(&path, &torn).unwrap();
    (whole, torn)
}

fn two_names_and_a_file_for_the_ledgers_name(
    scratch: &Scratch,
) -> ([std::path::PathBuf; 2], std::path::PathBuf, String) {
    let first = linked_beside(scratch);
    let second = first.with_file_name("ledger-copy-2");
    let fresh = first.with_file_name("fresh");
    let replacement = format!("{}\n", serde_json::to_string(&header()).unwrap());
    std::fs::write(&fresh, &replacement).unwrap();
    ([first, second], fresh, replacement)
}

#[test]
fn an_open_counts_the_links_of_the_file_it_holds_where_another_file_takes_the_ledgers_name() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let (_, torn) = torn_behind_one_row(&dir);
    let (names, fresh, replacement) = two_names_and_a_file_for_the_ledgers_name(&scratch);
    let (from, to) = (path.clone(), names.clone());
    let hook: Box<dyn FnOnce()> = Box::new(move || {
        for name in &to {
            std::fs::hard_link(&from, name).unwrap();
        }
        std::fs::rename(&fresh, &from).unwrap();
    });
    SCANNED.set(Some(hook));
    let opened = Book::open(&dir, &header()).map(drop);
    assert!(SCANNED.take().is_none(), "the open ran the exchange");
    assert_eq!(
        std::fs::metadata(&path).unwrap().nlink(),
        1,
        "the file now at the ledger's name has one link"
    );
    assert_eq!(
        opened,
        Err(LINKED.to_owned()),
        "the held file has two names"
    );
    for name in &names {
        assert_eq!(std::fs::read(name).unwrap(), torn, "the tail stands");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement);
}

#[test]
fn an_open_refuses_a_ledger_moved_from_its_name_behind_its_read_and_leaves_its_torn_tail() {
    let _quiet = spawn_quiet();
    for (at, takes) in [
        ("its read", "another file"),
        ("its read", "no entry"),
        ("its rereads", "another file"),
        ("its rereads", "no entry"),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(LEDGER);
        let (_, torn) = torn_behind_one_row(&dir);
        let planted = planted(&path);
        let (names, fresh, replacement) = two_names_and_a_file_for_the_ledgers_name(&scratch);
        let (from, moved, other) = (path.clone(), names[0].clone(), fresh.clone());
        let hook: Box<dyn FnOnce()> = Box::new(move || {
            std::fs::rename(&from, &moved).unwrap();
            if takes == "another file" {
                std::fs::rename(&other, &from).unwrap();
            }
        });
        match at {
            "its read" => {
                SCANNED.set(Some(hook));
                FAULT.set(Some(Fault::Reread));
            }
            _ => REREAD.set(Some(hook)),
        }
        REPAIR_SYNCS.set(0);
        let (opened, steps) = steps_of(vec![], || Book::open(&dir, &header()).map(drop));
        assert!(
            SCANNED.take().is_none() && REREAD.take().is_none(),
            "behind {at}, {takes}: the open ran the exchange"
        );
        assert_eq!(
            FAULT.take(),
            (at == "its read").then_some(Fault::Reread),
            "behind {at}, {takes}: the open ends ahead of its reread of the last whole row"
        );
        let held = std::fs::metadata(&names[0]).unwrap();
        assert_eq!(held.nlink(), 1, "behind {at}, {takes}: one name");
        assert_eq!(opened, Err(RENAMED.to_owned()), "behind {at}, {takes}");
        assert_eq!(
            std::fs::read(&names[0]).unwrap(),
            torn,
            "behind {at}, {takes}: the tail stands"
        );
        assert_eq!(
            held.modified().unwrap(),
            planted,
            "behind {at}, {takes}: no cut and no rewrite of the last row"
        );
        assert_eq!(REPAIR_SYNCS.get(), 0, "behind {at}, {takes}: no file sync");
        assert!(
            steps.is_empty(),
            "behind {at}, {takes}: no directory sync: {steps:?}"
        );
        match takes {
            "another file" => assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement),
            _ => assert!(listed(&dir).is_empty(), "no name is made"),
        }
    }
}

#[test]
fn a_second_name_made_between_the_lookup_of_the_ledgers_name_and_the_descriptors_read_is_refused() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let mut book = Book::create(&dir, &header()).unwrap();
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
    let standing = std::fs::read(&path).unwrap();
    let alias = linked_beside(&scratch);
    for call in ["room", "append"] {
        let (from, to) = (path.clone(), alias.clone());
        let hook: Box<dyn FnOnce()> = Box::new(move || std::fs::hard_link(&from, &to).unwrap());
        LOOKED.set(Some(hook));
        let refused = match call {
            "room" => book.room(Op::Fill, 4, 1, SESSION),
            _ => book.append(Op::Fill, 4, 1, SESSION).map(drop),
        };
        assert!(LOOKED.take().is_none(), "{call}: the check ran the link");
        assert_eq!(refused, Err(LINKED.to_owned()), "{call}");
        assert_eq!(std::fs::read(&path).unwrap(), standing, "{call}");
        assert_eq!(std::fs::read(&alias).unwrap(), standing, "{call}");
        std::fs::remove_file(&alias).unwrap();
    }
    assert_eq!(
        book.append(Op::Fill, 4, 1, SESSION).unwrap().seq,
        1,
        "the refusal leaves the book usable"
    );
}

#[test]
fn a_second_name_removed_between_the_lookup_of_the_ledgers_name_and_the_descriptors_read_is_refused()
 {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let mut book = Book::create(&dir, &header()).unwrap();
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
    let standing = std::fs::read(&path).unwrap();
    let alias = linked_beside(&scratch);
    for call in ["room", "append"] {
        std::fs::hard_link(&path, &alias).unwrap();
        let second = alias.clone();
        let hook: Box<dyn FnOnce()> = Box::new(move || std::fs::remove_file(&second).unwrap());
        LOOKED.set(Some(hook));
        let refused = match call {
            "room" => book.room(Op::Fill, 4, 1, SESSION),
            _ => book.append(Op::Fill, 4, 1, SESSION).map(drop),
        };
        assert!(LOOKED.take().is_none(), "{call}: the check ran the removal");
        assert!(!alias.exists(), "{call}: the second name is gone");
        assert_eq!(refused, Err(LINKED.to_owned()), "{call}");
        assert_eq!(std::fs::read(&path).unwrap(), standing, "{call}");
    }
    assert_eq!(
        book.append(Op::Fill, 4, 1, SESSION).unwrap().seq,
        1,
        "the refusal leaves the book usable"
    );
}

#[test]
fn a_held_book_refuses_room_and_append_where_the_ledgers_name_is_unread() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let mut book = Book::create(&dir, &header()).unwrap();
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
    let standing = std::fs::read(dir.join(LEDGER)).unwrap();
    let aside = scratch.path().join("aside");
    std::fs::rename(&dir, &aside).unwrap();
    std::fs::write(&dir, "no directory\n").unwrap();
    let unread = Err("the ledger: NotADirectory".to_owned());
    assert_eq!(book.room(Op::Fill, 4, 1, SESSION), unread);
    assert_eq!(book.append(Op::Fill, 4, 1, SESSION).map(drop), unread);
    assert_eq!(
        std::fs::read(aside.join(LEDGER)).unwrap(),
        standing,
        "the refusal writes nothing through the held descriptor"
    );
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&aside, &dir).unwrap();
    assert_eq!(
        book.append(Op::Fill, 4, 1, SESSION).unwrap().seq,
        1,
        "the refusal leaves the book usable"
    );
}

#[test]
fn a_held_book_refuses_room_and_append_while_its_file_is_of_another_length_than_its_rows_left() {
    let _quiet = spawn_quiet();
    const ROW: &[u8] =
        b"{\"seq\":1,\"op\":\"fill\",\"key\":9,\"version\":1,\"session\":12884901890}\n";
    type Change = fn(&std::fs::File, u64);
    let changes: [(&str, Change); 4] = [
        ("one whole row more", |other, len| {
            other.write_all_at(ROW, len).unwrap()
        }),
        ("one byte more", |other, len| {
            other.write_all_at(b"x", len).unwrap()
        }),
        ("one byte less", |other, len| {
            other.set_len(len - 1).unwrap()
        }),
        ("no byte", |other, _| other.set_len(0).unwrap()),
    ];
    for (change, changed) in changes {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(LEDGER);
        let mut book = Book::create(&dir, &header()).unwrap();
        assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
        let standing = std::fs::read(&path).unwrap();
        let len = standing.len() as u64;
        let other = OpenOptions::new().write(true).open(&path).unwrap();
        changed(&other, len);
        let stood = std::fs::read(&path).unwrap();
        assert_ne!(stood, standing, "{change}");
        assert_eq!(
            book.room(Op::Fill, 4, 1, SESSION),
            Err(RESIZED.to_owned()),
            "{change}"
        );
        assert_eq!(
            book.append(Op::Fill, 4, 1, SESSION),
            Err(RESIZED.to_owned()),
            "{change}"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            stood,
            "{change}: the refusal writes nothing at the book's offset"
        );
        other.set_len(len).unwrap();
        other.write_all_at(&standing, 0).unwrap();
        assert_eq!(book.room(Op::Fill, 4, 1, SESSION), Ok(()), "{change}");
        assert_eq!(
            book.append(Op::Fill, 4, 1, SESSION).unwrap().seq,
            1,
            "{change}: the refusal leaves the book usable once its file is of the book's length"
        );
        let appended = std::fs::read(&path).unwrap();
        assert!(appended.starts_with(&standing) && appended.len() > standing.len());
        assert!(appended.ends_with(b"\"key\":4,\"version\":1,\"session\":12884901890}\n"));
    }
}

#[test]
fn a_create_counts_the_links_of_the_file_it_holds_where_another_file_takes_the_ledgers_name() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(LEDGER);
    let unterminated = serde_json::to_string(&header()).unwrap();
    let (names, fresh, replacement) = two_names_and_a_file_for_the_ledgers_name(&scratch);
    let (from, to) = (path.clone(), names.clone());
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && fresh.exists() {
            for name in &to {
                std::fs::hard_link(&from, name).unwrap();
            }
            std::fs::rename(&fresh, &from).unwrap();
        }
    });
    let (created, _) = scripted(vec![], observe, || Book::create(&dir, &header()));
    assert_eq!(std::fs::metadata(&path).unwrap().nlink(), 1);
    assert_eq!(created.map(drop).unwrap_err(), LINKED);
    for name in &names {
        assert_eq!(std::fs::read_to_string(name).unwrap(), unterminated);
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement);
}

#[test]
fn a_create_refuses_where_its_file_is_moved_and_the_ledgers_name_holds_another_entry_or_none() {
    let _quiet = spawn_quiet();
    let unterminated = serde_json::to_string(&header()).unwrap();
    for takes in [
        "another file",
        "a symbolic link to the created file",
        "no entry",
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(LEDGER);
        let (names, fresh, replacement) = two_names_and_a_file_for_the_ledgers_name(&scratch);
        let (from, moved, other) = (path.clone(), names[0].clone(), fresh.clone());
        let mut exchanged = false;
        let observe = Box::new(move |step| {
            if step != RecordStep::DirectorySync || exchanged {
                return;
            }
            exchanged = true;
            std::fs::rename(&from, &moved).unwrap();
            match takes {
                "another file" => std::fs::rename(&other, &from).unwrap(),
                "no entry" => {}
                _ => std::os::unix::fs::symlink(&moved, &from).unwrap(),
            }
        });
        let (created, _) = scripted(vec![], observe, || Book::create(&dir, &header()));
        assert_eq!(created.map(drop), Err(TAKEN.to_owned()), "{takes}");
        let held = std::fs::metadata(&names[0]).unwrap();
        assert_eq!(held.nlink(), 1, "the created file holds its one new name");
        let stands = std::fs::read_to_string(&names[0]).unwrap();
        assert_eq!(stands, unterminated, "no line feed: {takes}");
        match takes {
            "another file" => {
                assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement);
                assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
            }
            "no entry" => assert!(listed(&dir).is_empty(), "no name is made"),
            _ => assert_eq!(std::fs::read_link(&path).unwrap(), names[0]),
        }
        if takes != "another file" {
            assert_eq!(std::fs::read_to_string(&fresh).unwrap(), replacement);
        }
    }
}

#[test]
fn the_ledgers_reader_admits_rows_that_end_in_a_carriage_return_and_a_line_feed() {
    let head = serde_json::to_string(&header()).unwrap();
    let row = "{\"seq\":0,\"op\":\"fill\",\"key\":3,\"version\":1,\"session\":12884901890}";
    let text = format!("{head}\r\n{row}\r\n");
    let line = super::ledger::Line {
        seq: 0,
        op: Op::Fill,
        key: 3,
        version: 1,
        session: SESSION,
    };
    let expected = Ledger {
        header: header(),
        lines: vec![line],
    };
    let read = |bounds: Bounds| {
        let blocks = io::BufReader::with_capacity(16, text.as_bytes());
        streamed(blocks, Some(&header()), bounds, &mut Vec::new())
    };
    let at = Bounds {
        row: row.len() + 2,
        ..BOUNDS
    };
    let admitted = read(at).unwrap();
    assert_eq!(admitted.ledger, expected);
    assert_eq!(
        (admitted.last, admitted.whole),
        ((head.len() + 2) as u64, text.len() as u64),
        "a carriage return is a byte of its row"
    );
    let short = Bounds {
        row: row.len() + 1,
        ..BOUNDS
    };
    match read(short) {
        Err(Unread::Row(why)) => assert_eq!(why, "the ledger's line 0 is past a row's bound"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_open_whose_cut_or_file_sync_fails_returns_no_book_and_syncs_behind_its_cut_and_rewrite() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (whole, torn) = torn_behind_one_row(dir);
    let failed = Err("the ledger: InputOutputError".to_owned());
    let open = || steps_of(vec![], || Book::open(dir, &header()).map(drop));

    FAULT.set(Some(Fault::Cut));
    let (opened, steps) = open();
    assert_eq!(FAULT.get(), None, "the open reached its cut");
    assert_eq!(opened, failed);
    assert_eq!(std::fs::read(&path).unwrap(), torn, "the tail stands");
    assert!(steps.is_empty(), "no directory sync: {steps:?}");

    for standing in [&whole, &torn] {
        std::fs::write(&path, standing).unwrap();
        let planted = planted(&path);
        REPAIR_SYNCS.set(0);
        FAULT.set(Some(Fault::Settle));
        let (opened, steps) = open();
        assert_eq!(FAULT.get(), None, "the open reached its file sync");
        assert_eq!(opened, failed);
        assert_eq!(REPAIR_SYNCS.get(), 1);
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(
            modified > planted,
            "the last row is written again ahead of the file sync"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            whole,
            "the cut comes ahead of the file sync"
        );
        assert!(steps.is_empty(), "no directory sync: {steps:?}");
    }
    let (ledger, _) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
}

#[test]
fn a_create_whose_directory_sync_fails_leaves_another_file_that_took_the_ledgers_name() {
    let _quiet = spawn_quiet();
    let left = format!("the ledger: InputOutputError; {LEFT}");
    assert_eq!(
        LEFT,
        "the ledger's name was left, and create wrote no line feed behind the created file's header"
    );
    let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let unterminated = serde_json::to_string(&header()).unwrap();
    let runs = [
        (RecordStep::DirectorySync, false),
        (RecordStep::DirectorySync, true),
        (RecordStep::Unlink, false),
    ];
    for (at, linked) in runs {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(LEDGER);
        let (names, fresh, replacement) = two_names_and_a_file_for_the_ledgers_name(&scratch);
        let (from, other, alias) = (path.clone(), fresh.clone(), names[0].clone());
        let mut exchanged = false;
        let observe = Box::new(move |step| {
            if step != at || exchanged {
                return;
            }
            exchanged = true;
            if linked {
                std::fs::hard_link(&from, &alias).unwrap();
                std::fs::remove_file(&from).unwrap();
                std::os::unix::fs::symlink(&alias, &from).unwrap();
            } else {
                std::fs::rename(&other, &from).unwrap();
            }
        });
        let (created, reached) =
            scripted(vec![unsynced], observe, || Book::create(&dir, &header()));
        let what = format!("an exchange at {at:?}, linked: {linked}");
        assert_eq!(created.map(drop).unwrap_err(), left, "{what}");
        let steps: Vec<_> = reached.into_iter().map(|(step, _)| step).collect();
        assert_eq!(
            steps,
            [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
            "the failed create reaches no unlink: {what}"
        );
        assert_eq!(listed(&dir), ["ledger"], "{what}");
        let standing = std::fs::symlink_metadata(&path).unwrap();
        assert_eq!(standing.file_type().is_symlink(), linked);
        let exchanged = at == RecordStep::DirectorySync;
        let (held, bytes) = match (exchanged, linked) {
            (true, true) => (&names[0], &unterminated),
            (true, false) => (&path, &replacement),
            (false, _) => (&path, &unterminated),
        };
        assert_eq!(&std::fs::read_to_string(held).unwrap(), bytes, "{what}");
        assert_eq!(std::fs::metadata(held).unwrap().nlink(), 1);
        if exchanged && linked {
            let through = std::fs::read_to_string(&path).unwrap();
            assert_eq!(through, unterminated, "{what}: through the link");
        }
        if !exchanged {
            let kept = std::fs::read_to_string(&fresh).unwrap();
            assert_eq!(kept, replacement, "no unlink step ran the exchange");
        }
    }

    for changed in [false, true] {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(LEDGER);
        let (names, fresh, _) = two_names_and_a_file_for_the_ledgers_name(&scratch);
        let replacement = format!("{} \n", serde_json::to_string(&header()).unwrap());
        std::fs::write(&fresh, &replacement).unwrap();
        let replaced = {
            let meta = std::fs::metadata(&fresh).unwrap();
            (meta.dev(), meta.ino())
        };
        let (from, to, other) = (path.clone(), names.clone(), fresh.clone());
        let observe = Box::new(move |step| {
            if step != RecordStep::DirectorySync || !other.exists() {
                return;
            }
            for name in &to {
                std::fs::hard_link(&from, name).unwrap();
            }
            std::fs::rename(&other, &from).unwrap();
            if changed {
                let mut saved = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&to[0])
                    .unwrap();
                io::Write::write_all(&mut saved, b"\n").unwrap();
            }
        });
        let (created, _) = scripted(vec![unsynced], observe, || Book::create(&dir, &header()));
        let what = format!("two saved names, the original changed on the error path: {changed}");
        assert_eq!(created.map(drop).unwrap_err(), left, "{what}");
        assert_eq!(std::fs::metadata(&names[0]).unwrap().nlink(), 2, "{what}");
        let expected = match changed {
            true => format!("{unterminated}\n"),
            false => unterminated.clone(),
        };
        for name in &names {
            let saved = std::fs::read_to_string(name).unwrap();
            assert_eq!(saved, expected, "{what}: {}", name.display());
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            replacement,
            "{what}"
        );
        let at_path = std::fs::symlink_metadata(&path).unwrap();
        assert!(at_path.is_file(), "{what}");
        assert_eq!((at_path.dev(), at_path.ino()), replaced, "{what}");
    }
}

#[test]
fn an_open_refuses_a_ledger_whose_tail_or_length_changes_between_its_read_and_its_cut() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (whole, _) = torn_behind_one_row(dir);
    let line = super::ledger::Line {
        seq: 1,
        op: Op::Fill,
        key: 4,
        version: 1,
        session: SESSION,
    };
    let row = serde_json::to_string(&line).unwrap();
    let stands = |tail: &str| [whole.as_slice(), tail.as_bytes()].concat();
    let fed = format!("{row}\n");
    let cases = [
        (
            stands(&row),
            row.len(),
            true,
            "a line feed added behind the tail",
        ),
        (
            stands(&format!("{row} ")),
            row.len(),
            false,
            "the tail's last byte",
        ),
        (whole.clone(), 0, true, "a whole row behind a whole ledger"),
    ];
    let behind = |at: At| (cases.iter()).map(move |case| (at, case));
    let lengthened = |at: At| behind(at).filter(|(_, (_, _, longer, _))| *longer);
    let rows = behind(At::Read)
        .chain(behind(At::FirstLookup))
        .chain(lengthened(At::Rereads))
        .chain(lengthened(At::LastLookup));
    for (at, (standing, kept, longer, what)) in rows {
        let what = format!("behind {at:?}, {what}");
        assert_eq!(
            *longer,
            standing.len() < stands(&fed).len(),
            "{what}: the row's writer lengthens the ledger"
        );
        std::fs::write(&path, standing).unwrap();
        let more = fed[*kept..].to_owned();
        let at_byte = (whole.len() + kept) as u64;
        let written = [&standing[..whole.len() + kept], more.as_bytes()].concat();
        assert_eq!(written, stands(&fed), "{what}");
        let target = path.clone();
        let hook: Box<dyn FnOnce()> = Box::new(move || {
            let file = OpenOptions::new().write(true).open(&target).unwrap();
            file.write_all_at(more.as_bytes(), at_byte).unwrap();
            drop(file);
            planted(&target);
        });
        at.plant(hook);
        let ahead_of_the_reread = at == At::FirstLookup && *longer;
        FAULT.set(ahead_of_the_reread.then_some(Fault::Reread));
        REPAIR_SYNCS.set(0);
        let (refused, steps) = steps_of(vec![], || Book::open(dir, &header()).map(drop));
        assert!(
            SCANNED.take().is_none() && REREAD.take().is_none() && LOOKED.take().is_none(),
            "{what}: the open ran the writer"
        );
        assert_eq!(refused, Err(MOVED.to_owned()), "{what}");
        assert_eq!(
            FAULT.take(),
            ahead_of_the_reread.then_some(Fault::Reread),
            "{what}: the first compare of the length ends the open ahead of its reread"
        );
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let planted = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        assert_eq!(modified, planted, "no write behind the writer's: {what}");
        assert_eq!(std::fs::read(&path).unwrap(), written, "{what}");
        assert_eq!(REPAIR_SYNCS.get(), 0, "{what}");
        assert!(steps.is_empty(), "{what}: no directory sync: {steps:?}");
        let (ledger, book) = Book::open(dir, &header()).unwrap().unwrap();
        drop(book);
        assert_eq!(
            ledger.lines.len(),
            2,
            "{what}: the next open reads both rows"
        );
        assert_eq!(std::fs::read(&path).unwrap(), written, "{what}");
    }
}

#[test]
fn an_open_refuses_a_ledger_cut_into_its_last_whole_row_behind_its_read_as_changed_in_length() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (whole, torn) = torn_behind_one_row(dir);
    let short = whole.len() - 3;
    for (at, standing) in [
        (At::Read, &whole),
        (At::Read, &torn),
        (At::Rereads, &whole),
        (At::Rereads, &torn),
    ] {
        std::fs::write(&path, standing).unwrap();
        let target = path.clone();
        let hook: Box<dyn FnOnce()> = Box::new(move || {
            let file = OpenOptions::new().write(true).open(&target).unwrap();
            file.set_len(short as u64).unwrap();
            drop(file);
            planted(&target);
        });
        at.plant(hook);
        REPAIR_SYNCS.set(0);
        let (refused, steps) = steps_of(vec![], || Book::open(dir, &header()).map(drop));
        assert!(
            SCANNED.take().is_none() && REREAD.take().is_none() && LOOKED.take().is_none(),
            "behind {at:?}: the open ran the cut"
        );
        assert_eq!(refused, Err(MOVED.to_owned()), "behind {at:?}");
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let planted = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        assert_eq!(modified, planted, "behind {at:?}: no write behind the cut");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            whole[..short],
            "behind {at:?}"
        );
        assert_eq!(REPAIR_SYNCS.get(), 0, "behind {at:?}");
        assert!(
            steps.is_empty(),
            "behind {at:?}: no directory sync: {steps:?}"
        );
    }
}

#[test]
fn an_open_whose_reread_of_the_tail_fails_leaves_the_torn_ledger_as_it_stands() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    let (whole, torn) = torn_behind_one_row(dir);
    let planted = planted(&path);
    FAULT.set(Some(Fault::Tail));
    let refused = Book::open(dir, &header()).map(drop).unwrap_err();
    assert_eq!(FAULT.get(), None, "the open reached its read of the tail");
    assert_eq!(refused, "the ledger: InputOutputError");
    assert_eq!(std::fs::read(&path).unwrap(), torn, "the tail stands");
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(modified, planted, "no write behind the failed read");
    let (ledger, _) = Book::open(dir, &header()).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), whole);
}

#[test]
fn the_parser_admits_a_row_at_the_row_bound_and_refuses_one_byte_more() {
    let head = serde_json::to_string(&header()).unwrap() + "\n";
    let padded = |len: usize| {
        let row = "\"seq\":0,\"op\":\"fill\",\"key\":3,\"version\":1,\"session\":12884901890}\n";
        format!("{{{}{row}", " ".repeat(len - row.len() - 1))
    };
    let at = format!("{head}{}", padded(BOUNDS.row));
    assert_eq!(at.len(), head.len() + BOUNDS.row);
    assert_eq!(Ledger::parse(&at, Some(&header())).unwrap().lines.len(), 1);
    let past = format!("{head}{}", padded(BOUNDS.row + 1));
    assert_eq!(
        Ledger::parse(&past, Some(&header())).unwrap_err(),
        "the ledger's line 0 is past a row's bound"
    );
    let long = format!("{{{}{}", " ".repeat(BOUNDS.row), &head[1..]);
    assert_eq!(
        Ledger::parse(&long, Some(&header())).unwrap_err(),
        "the ledger holds no header line"
    );
}

/// `Book::bare` is the look at the ledger of a cycle none of whose acts was sent. No entry is no ledger, and a
/// header line alone is the ledger with its lock. A first row, that row torn, a header with no line feed, a header
/// of another cycle and a directory at the name are each refused, and behind each refusal the entry holds the bytes
/// it held: where `Book::open` cuts a torn tail, the look writes nothing.
#[test]
fn a_bare_look_takes_no_entry_or_a_header_line_alone_and_writes_no_byte() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let path = dir.join(LEDGER);
    assert!(matches!(Book::bare(dir, &header()), Ok(None)), "no entry");
    assert_eq!(listed(dir).len(), 0, "the look creates no entry");

    drop(Book::create(dir, &header()).unwrap());
    let head = std::fs::read_to_string(&path).unwrap();
    assert_eq!(head, serde_json::to_string(&header()).unwrap() + "\n");
    let (ledger, held) = Book::bare(dir, &header()).unwrap().unwrap();
    assert_eq!((&ledger.header, ledger.lines.len()), (&header(), 0));
    for _ in 0..2 {
        let second = Book::bare(dir, &header()).map(drop).unwrap_err();
        assert_eq!(second, "the ledger has another writer", "the look's lock");
        let opened = Book::open(dir, &header()).map(drop).unwrap_err();
        assert_eq!(opened, "the ledger has another writer", "the look's lock");
    }
    drop(held);
    let mut book = Book::bare(dir, &header()).unwrap().unwrap().1;
    assert_eq!(book.append(Op::Fill, 3, 1, SESSION).unwrap().seq, 0);
    drop(book);
    let row = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        row.lines().count(),
        2,
        "the look's book appends the first row"
    );

    let foreign = serde_json::to_string(&Header::new("made-run-2", 4, SEED, 12)).unwrap() + "\n";
    let another = "the ledger is of another form, run, cycle, seed or key count";
    let rows = [
        ("a first row", row.clone(), BARE),
        ("a torn row", format!("{head}{{\"seq\":0"), BARE),
        ("a torn tail of one byte", format!("{head}{{"), BARE),
        (
            "a header with no line feed",
            head.trim_end().to_owned(),
            "the ledger holds no header line",
        ),
        ("a header of another cycle", foreign, another),
        ("no byte", String::new(), "the ledger holds no header line"),
    ];
    for (what, standing, refusal) in rows {
        std::fs::write(&path, &standing).unwrap();
        let refused = Book::bare(dir, &header()).map(drop).unwrap_err();
        assert_eq!(refused, refusal, "{what}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), standing, "{what}");
    }
    // The same torn file under `Book::open`, the reader that repairs: its tail is cut.
    let torn = format!("{head}{{\"seq\":0");
    std::fs::write(&path, &torn).unwrap();
    drop(Book::open(dir, &header()).unwrap().unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), head, "open cuts");

    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let refused = Book::bare(dir, &header()).map(drop).unwrap_err();
    assert!(refused.starts_with("the ledger"), "a directory: {refused}");
    assert!(path.is_dir(), "the directory stands");
}
