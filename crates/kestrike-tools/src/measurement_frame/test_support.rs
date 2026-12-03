use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded.json")).expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn document() -> &'static Object {
    &RECORDED
}

pub(crate) fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

pub(crate) fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

/// `shell_word` returns `text` as one word of shell text: `text` between apostrophes, with each
/// apostrophe of `text` written as `'\''`, which closes the quoted segment, adds an escaped
/// apostrophe and opens the next segment. Between apostrophes the shell reads every character as
/// itself, so shell metacharacters in NUL-free `text` remain literal. Git reads an entry of
/// `GIT_CONFIG_PARAMETERS` in the same form: quoted whole, with an apostrophe as `'\''`.
///
/// # Panics
///
/// `shell_word` panics where `text` is not UTF-8.
pub(crate) fn shell_word(text: impl AsRef<OsStr>) -> String {
    let text = text
        .as_ref()
        .to_str()
        .expect("a stand-in's script is UTF-8");
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// `printed` returns the shell command that writes `line` and a line feed to standard output:
/// `printf '%s\n'` with `line` as one [`shell_word`]. The `%s` conversion copies its argument, so
/// a backslash in `line` reaches the output as it stands.
pub(crate) fn printed(line: &str) -> String {
    format!("printf '%s\\n' {}", shell_word(line))
}

/// `record` returns one build message as [`json::text`] writes it: an object whose `reason` is
/// `reason`, whose `target` holds the `name` `target`, and whose `executable` is `executable`.
/// [`json::text`] writes each code point from U+0020 through U+007E as itself, except a quotation
/// mark and a backslash, and escapes every other one, so the message is one line of printable ASCII
/// for each path, also where [`Text::splitlines`] would split the path's own characters.
pub(crate) fn record(reason: &str, target: &str, executable: &Path) -> String {
    let mut named = Object::new();
    named.insert("name", Value::String(Text::from(target)));
    let mut message = Object::new();
    message.insert("reason", Value::String(Text::from(reason)));
    message.insert("target", Value::Object(named));
    message.insert(
        "executable",
        Value::String(Text::from_os(executable.as_os_str())),
    );
    json::text(&Value::Object(message))
}

/// `artifact` is the [`record`] with the reason `compiler-artifact` and the target
/// `source-anchors`: the message that names `executable` as the lister.
pub(crate) fn artifact(executable: &Path) -> String {
    record("compiler-artifact", "source-anchors", executable)
}

/// `Opens` watches one directory for `IN_OPEN`, `IN_ACCESS` and `IN_CLOSE_NOWRITE` events. The queue
/// merges an event into an identical event queued just before it, so an `IN_ACCESS` between two opens
/// of one file keeps the two opens apart, also where a forked child holds the file open after the
/// reader closes its descriptor.
pub(crate) struct Opens(File);

impl Opens {
    pub(crate) fn of(directory: &Path) -> Self {
        let name =
            CString::new(directory.as_os_str().as_bytes()).expect("a path without a NUL byte");
        // SAFETY: `inotify_init1` takes these flags by value and returns a new descriptor that the
        // caller owns.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(queue >= 0, "inotify_init1: {}", io::Error::last_os_error());
        // SAFETY: `queue` is the open descriptor that `inotify_init1` returned, owned here alone.
        let queue = unsafe { OwnedFd::from_raw_fd(queue) };
        let events = libc::IN_OPEN | libc::IN_ACCESS | libc::IN_CLOSE_NOWRITE;
        // SAFETY: `queue` is open, and `name` is a NUL-terminated string that outlives the call.
        let watch = unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), events) };
        assert!(
            watch >= 0,
            "inotify_add_watch: {}",
            io::Error::last_os_error()
        );
        Self(File::from(queue))
    }

    /// `opened` reads the queue until a read returns `WouldBlock` and returns, in queue order, the
    /// names of the `IN_OPEN` events it reads. Each call consumes the events it reads, and the same
    /// call can read events that arrive before a read returns `WouldBlock`. `opened` skips an event
    /// whose mask contains `IN_ISDIR`: an open of the watched directory itself, which carries no
    /// name, and an open of a directory inside it. A walk of the watched directory makes both. A
    /// read that fails other than with `WouldBlock` fails the case, and so does an event whose mask
    /// contains `IN_Q_OVERFLOW`.
    pub(crate) fn opened(&mut self) -> Vec<String> {
        let mut names = Vec::new();
        let mut records = vec![0_u8; 1 << 16];
        loop {
            let read = match self.0.read(&mut records) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return names,
                Err(error) => panic!("the watch's queue reads: {error}"),
            };
            assert!(read > 0, "the watch's queue ended");
            names.extend(opened_in(&records[..read]));
        }
    }
}

/// `opened_in` returns, in order, the names of the `IN_OPEN` events of files in `records`, the
/// bytes of one read of an inotify queue.
///
/// # Panics
///
/// An event's mask contains `IN_Q_OVERFLOW`: the kernel dropped events, so the names read are not
/// every open.
fn opened_in(records: &[u8]) -> Vec<String> {
    let head = std::mem::size_of::<libc::inotify_event>();
    let (mut names, mut at) = (Vec::new(), 0);
    while at < records.len() {
        let field = |offset: usize| {
            let bytes = &records[at + offset..at + offset + 4];
            u32::from_ne_bytes(bytes.try_into().expect("four bytes"))
        };
        let mask = field(std::mem::offset_of!(libc::inotify_event, mask));
        let length = usize::try_from(field(std::mem::offset_of!(libc::inotify_event, len)))
            .expect("a name length fits in usize");
        assert!(
            mask & libc::IN_Q_OVERFLOW == 0,
            "the watch's queue overflowed and dropped events"
        );
        let name = &records[at + head..at + head + length];
        if mask & libc::IN_OPEN != 0 && mask & libc::IN_ISDIR == 0 {
            let end = name.iter().position(|&byte| byte == 0).unwrap_or(length);
            names.push(String::from_utf8_lossy(&name[..end]).into_owned());
        }
        at += head + length;
    }
    names
}

#[cfg(test)]
#[path = "test_support_tests.rs"]
mod tests;
