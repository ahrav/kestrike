//! Each event's admitted input comes from its recorded row.

use std::ffi::{CString, OsString};
use std::fs::OpenOptions;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::{LazyLock, mpsc};
use std::thread;
use std::time::Duration;

use super::register::try_strict_json;
use super::run;
use crate::heap::limited;
use crate::json::{self, Object, Value};

pub(super) static DOCUMENT: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("gate_recorded.json")).unwrap());

pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(obj) = value else {
        panic!("expected object")
    };
    obj
}

pub(super) fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    object(v)
        .get(key)
        .unwrap_or_else(|| panic!("missing {key}"))
}

pub(super) fn ascii_or_utf8(value: &Value) -> &str {
    let Value::String(s) = value else {
        panic!("expected string")
    };
    s.to_str().unwrap()
}

pub(super) fn items(v: &Value) -> &[Value] {
    let Value::Array(a) = v else {
        panic!("expected array")
    };
    a
}

pub(super) fn event_jobs(event: &str) -> Object {
    let row = items(field(&DOCUMENT, "rows"))
        .iter()
        .find(|r| ascii_or_utf8(field(r, "name")) == event)
        .unwrap();
    let Value::Object(jobs) = json::parse(ascii_or_utf8(field(row, "results"))).unwrap() else {
        panic!("expected jobs")
    };
    jobs
}

pub(super) fn execute(args: &[&str], results: Option<&[u8]>) -> (u8, String, String) {
    let args = args.iter().map(OsString::from).collect::<Vec<_>>();
    let (mut out, mut err) = (vec![], vec![]);
    let code = run(&args, results, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

pub(super) static SHAPES: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("shapes_recorded.json")).unwrap());

pub(super) fn recorded_rows(function: &str) -> Vec<&'static Value> {
    items(field(&SHAPES, "rows"))
        .iter()
        .filter(|row| ascii_or_utf8(field(row, "fn")) == function)
        .collect()
}

pub(super) fn args(row: &Value) -> &[Value] {
    items(field(row, "args"))
}

pub(super) fn case(row: &Value) -> &str {
    ascii_or_utf8(field(row, "case"))
}

/// The count of the numbers in the array that makes a document of a no-room case wide: the
/// reader keeps them in one array, which it grows by doubling up to this count of values.
pub(super) const WIDE: usize = 1 << 14;

/// The thread's limit under which that reader finds no room: a quarter of the array's last
/// reservation. A number takes two bytes of the document's text and one value of the array, so
/// the text is read in requests below the limit, and the array's reservation is the first
/// request of a read above it.
pub(super) const ROOM: usize = WIDE / 4 * size_of::<Value>();

/// `wide` is a JSON array of [`WIDE`] values: `first`, then `rest` at each further place.
pub(super) fn wide(first: &str, rest: &str) -> String {
    format!("[{first}{}]", format!(",{rest}").repeat(WIDE - 1))
}

/// `no_room` is the reader's own sentence for the reservation it is refused under [`ROOM`]
/// while it reads `document`, a text that holds a [`wide`] array: room for one more value of
/// that array.
pub(super) fn no_room(document: &str) -> String {
    let read = limited(ROOM, || try_strict_json(document).map(drop));
    let room = read.expect_err("the reader finds no room").to_string();
    let one = size_of::<Value>();
    assert_eq!(room, format!("{one} more bytes do not fit in memory"));
    room
}

/// The read buffer's own sentence for the reservation it is refused under [`ROOM`] while it
/// reads a [`padded`] file: the buffer takes the file in chunks of 8,192 bytes and doubles,
/// so the first request above the limit is the room for one more chunk.
pub(super) const BUFFER_NO_ROOM: &str = "8192 more bytes do not fit in memory";

/// `padded` is `document` with spaces behind it up to twice [`ROOM`] bytes: a text that reads
/// as `document` does and that a read buffer under the thread's limit [`ROOM`] cannot hold.
pub(super) fn padded(document: &str) -> String {
    let spaces = (2 * ROOM).saturating_sub(document.len());
    format!("{document}{}", " ".repeat(spaces))
}

/// `FIFO_WAIT` bounds a case's wait for the outcome of a read whose path holds a FIFO.
const FIFO_WAIT: Duration = Duration::from_secs(20);

pub(super) fn fifo_at(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that lives for the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

/// `unwaited` runs `read` on a worker thread and panics if the worker fails to send the result
/// of `read` within [`FIFO_WAIT`].
pub(super) fn unwaited<T: Send + 'static>(
    fifo: &Path,
    read: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (answer, answered) = mpsc::channel();
    thread::spawn(move || answer.send(read()).ok());
    let read = answered.recv_timeout(FIFO_WAIT);
    if read.is_err() {
        let mut writing = OpenOptions::new();
        writing.write(true).custom_flags(libc::O_NONBLOCK);
        writing.open(fifo).ok();
    }
    read.expect("the read waits for no writer")
}

#[cfg(target_os = "linux")]
pub(super) struct Opens(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
impl Opens {
    pub(super) fn of(directories: &[&Path]) -> Self {
        use rustix::fs::inotify::{CreateFlags, WatchFlags, add_watch, init};
        let queue = init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).expect("the queue is made");
        // The inotify queue coalesces successive identical unread events. An intervening
        // `ACCESS` or `CLOSE_NOWRITE` event keeps two `OPEN` events for the same entry distinct.
        let events = WatchFlags::OPEN | WatchFlags::ACCESS | WatchFlags::CLOSE_NOWRITE;
        for directory in directories {
            add_watch(&queue, *directory, events).expect("the watch is added");
        }
        Self(queue)
    }

    pub(super) fn names(&mut self) -> Vec<OsString> {
        use rustix::fs::inotify::{ReadFlags, Reader};
        let mut records = [std::mem::MaybeUninit::<u8>::uninit(); 4096];
        let mut reader = Reader::new(&self.0, &mut records);
        let mut names = Vec::new();
        loop {
            match reader.next() {
                Ok(record) if record.events().contains(ReadFlags::OPEN) => names.extend(
                    record
                        .file_name()
                        .map(|name| std::ffi::OsStr::from_bytes(name.to_bytes()).to_owned()),
                ),
                Ok(_) => {}
                Err(rustix::io::Errno::AGAIN) => break,
                Err(error) => panic!("the watch's queue reads: {error}"),
            }
        }
        names.sort();
        names
    }
}
