use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use crate::hit_gate::test_support::UNFIT_ZEROS;
use crate::json::{self, Object, Value};
use crate::measurement_frame::IDENTITY;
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

/// `padded_key` returns the cell key `key` with its last value, `n_max`, replaced by an array of
/// [`UNFIT_ZEROS`] zeros written with no space, and its first ten values in the layout of
/// [`json::line`]. The padded key names the campaign and the term that `key` names. The decode of
/// the appended array finds no room under the thread limit
/// [`UNFIT_LIMIT`](crate::hit_gate::test_support::UNFIT_LIMIT), and its text takes under half of that
/// limit. The helper bounds neither the first ten values nor a file that holds the key: each case
/// that reads such a file shows for its own fixture that the read and the parse fit under that limit.
///
/// # Panics
///
/// `padded_key` panics where `key` is no JSON array of as many values as [`IDENTITY`] names.
pub(crate) fn padded_key(key: &str) -> String {
    let Ok(Value::Array(mut values)) = json::parse(key) else {
        panic!("a cell key is a JSON array");
    };
    assert_eq!(values.len(), IDENTITY.len(), "a cell key's values");
    values.pop();
    let head = json::line(&Value::Array(values));
    let head = head.strip_suffix(']').expect("an array's text");
    format!("{head}, [{}]]", vec!["0"; UNFIT_ZEROS].join(","))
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

/// `Opens` watches one directory for the opens of the files in it. [`Opens::of`] counts the opens of
/// every process of the host, and [`Opens::own`] counts the opens of the test process.
///
/// The inotify queue holds `IN_OPEN`, `IN_ACCESS` and `IN_CLOSE_NOWRITE` events and merges an event
/// into an identical event queued just before it, so an `IN_ACCESS` between two opens of one file
/// keeps the two opens apart, also where a forked child holds the file open after the reader closes
/// its descriptor.
pub(crate) struct Opens {
    queue: File,
    owners: Option<File>,
}

/// `SETTLED` bounds the repeated passes of [`settled`], which [`Opens::opened`],
/// [`Opens::present`] and [`Opens::counted`] run for a watch that [`Opens::own`] made, from the
/// first pass in which the group holds an event.
const SETTLED: Duration = Duration::from_secs(10);

pub(crate) const NEEDS: &str =
    "docs/agents/ci.md states what a host needs for the cases that take Opens::own";

impl Opens {
    /// `of` watches `directory` and counts an open by any process: a thread of the test process, a
    /// child the case starts and every other program of the host. A case that counts by `of` needs
    /// a host where no other program opens the files of `directory` while the case runs: a program
    /// that reads each new file adds one entry for each file it opens.
    pub(crate) fn of(directory: &Path) -> Self {
        Self {
            queue: watched(directory, 0),
            owners: None,
        }
    }

    /// `own` watches `directory` as [`Opens::of`] does and adds a fanotify mark.
    /// [`Opens::opened`] uses the group's events to select the opens by the test process. The group
    /// queues one `FAN_OPEN` event for a file of `directory` and an opening process, with the
    /// file's name, and merges into an unread event each further open of that file by that process.
    /// An event carries this process's id where any thread of this process opened the file. For
    /// other processes (including children), the event carries zero, or the opening process's id
    /// where this process holds `CAP_SYS_ADMIN`. A case that counts a child's opens takes
    /// [`Opens::of`].
    ///
    /// The inotify watch stands before the group's mark, so an open between the two enters the
    /// inotify queue alone. `own` reads both queues as [`Opens::opened`] does before it returns and
    /// drops what they hold, that open included.
    ///
    /// `own` also gives each regular file that stands in `directory` an inotify watch of its own in
    /// the same queue. An open of such a file queues the directory's event and then the file's, so
    /// two opens of it that do not overlap are never adjacent events and the queue holds each of
    /// them. Two processes that open the file at the same instant can queue both directory events
    /// ahead of both file events, and the queue then merges the two directory events. A file made
    /// after `own` returns has the directory's watch alone, which `own` also sets for `IN_MODIFY`
    /// and `IN_CLOSE_WRITE`: a write or the close of a writing open stands between that open and
    /// the next.
    ///
    /// # Panics
    ///
    /// `own` panics with the call's name and its error where `fanotify_init` or `fanotify_mark`
    /// fails. A kernel before Linux 5.13 and a seccomp filter refuse `fanotify_init` to a process
    /// without `CAP_SYS_ADMIN`, and `fanotify_init` fails with `EMFILE` where the user holds
    /// `fs.fanotify.max_user_groups` groups. `fanotify_mark` fails where the file system of
    /// `directory` gives no file handle for it. `own` also panics where a file's watch cannot be
    /// added: each regular file of `directory` takes one of the user's
    /// `fs.inotify.max_user_watches`, must be readable and must still stand when it is watched.
    pub(crate) fn own(directory: &Path) -> Self {
        let queue = watched(directory, libc::IN_MODIFY | libc::IN_CLOSE_WRITE);
        let name = spelled(directory);
        let flags = libc::FAN_CLASS_NOTIF
            | libc::FAN_REPORT_DFID_NAME
            | libc::FAN_CLOEXEC
            | libc::FAN_NONBLOCK;
        // SAFETY: `fanotify_init` takes both flag words by value and returns a new descriptor that
        // the caller owns.
        let group = unsafe { libc::fanotify_init(flags, 0) };
        assert!(
            group >= 0,
            "fanotify_init: {} ({NEEDS})",
            io::Error::last_os_error()
        );
        // SAFETY: `group` is the open descriptor that `fanotify_init` returned, owned here alone.
        let group = unsafe { OwnedFd::from_raw_fd(group) };
        // SAFETY: `group` is open, and `name` is a NUL-terminated string that outlives the call.
        let marked = unsafe {
            libc::fanotify_mark(
                group.as_raw_fd(),
                libc::FAN_MARK_ADD | libc::FAN_MARK_ONLYDIR,
                libc::FAN_OPEN | libc::FAN_EVENT_ON_CHILD,
                libc::AT_FDCWD,
                name.as_ptr(),
            )
        };
        assert!(
            marked == 0,
            "fanotify_mark: {} ({NEEDS})",
            io::Error::last_os_error()
        );
        for entry in std::fs::read_dir(directory).expect("the watched directory lists") {
            let entry = entry.expect("the watched directory lists");
            if entry.file_type().expect("an entry has a type").is_file() {
                watch(&queue, &entry.path(), libc::IN_OPEN);
            }
        }
        let mut opens = Self {
            queue,
            owners: Some(File::from(group)),
        };
        opens.opened();
        opens
    }

    /// `opened` reads the queue until a read returns `WouldBlock` and returns, in queue order, the
    /// names of the `IN_OPEN` events it reads. Each call consumes the events it reads, and the same
    /// call can read events that arrive before a read returns `WouldBlock`. `opened` skips an event
    /// whose mask contains `IN_ISDIR`: an open of the watched directory itself, which carries no
    /// name, and an open of a directory inside it. A walk of the watched directory makes both. A
    /// read that fails other than with `WouldBlock` fails the case, and so does an event whose mask
    /// contains `IN_Q_OVERFLOW`.
    ///
    /// For a watch that [`Opens::own`] made, `opened` drains the inotify queue and then the fanotify
    /// group, and repeats both until the group yields no events. Each event read from the group was
    /// queued before the last read of the inotify queue, and each inotify event read was queued
    /// before the last read of the group. `opened` returns [`own_among`] of the two lists.
    ///
    /// After [`Opens::own`] installs a regular file's own `IN_OPEN` watch, the inotify queue holds
    /// each subsequent open of the file that overlaps no other open of it as an event of its own,
    /// so the count for its name is at
    /// least the test process's opens of it: an event of another process stands for at least one
    /// open by that process, and [`own_among`] leaves out one entry for each such event. Another
    /// process that opens one file twice between two reads of the group makes one event, and one
    /// of its two opens stays in the count. For a file made later, the inotify queue merges two
    /// adjacent `IN_OPEN` events of its name, as it does for [`Opens::of`]: where another process
    /// opens the file directly behind an open by this process, with no read, write or close between
    /// them,
    /// the queue holds one entry for the two, and the count can be one below the test process's
    /// opens. An open by another process whose two events fall on either side of the last reads of
    /// a call is split between two calls: the call that holds its group event alone can count one
    /// below this process's opens, and the call that holds its inotify event alone one above. An
    /// open by another process that overlaps an open of another file by this process can stand in
    /// the two queues in opposite orders. The other process's entry then can lie outside the
    /// fixed places that [`own_among`] reads around its event, where it stays and the count is one
    /// above this process's opens. It can also lie between them beside an entry of this process,
    /// where the count holds and the order can differ from this process's. [`Opens::counted`]
    /// subtracts the other process's event from the name's entries wherever that entry lies, so
    /// both placements yield the same count for that name; [`counted_among`] states the limits of
    /// that count.
    ///
    /// # Panics
    ///
    /// For a watch that [`Opens::own`] made, `opened` panics where [`settled`] or [`own_among`]
    /// panics.
    pub(crate) fn opened(&mut self) -> Vec<String> {
        let Some(group) = &mut self.owners else {
            return drained(&mut self.queue, opened_in);
        };
        let (names, events) = settled(&mut self.queue, group);
        own_among(names, &events)
    }

    /// `present` returns, sorted and each once, the names of the files that this process opened at
    /// least once since the last read of the watch. It reads both queues as [`Opens::opened`] does,
    /// so a later read of any kind starts behind the same opens. `present` returns
    /// [`present_among`] of the group's events. Each event identifies whether this process opened
    /// the file. The group's events determine membership even when [`Opens::opened`] panics over
    /// an undecided order. Opens by other processes leave the result unchanged. Use
    /// [`Opens::counted`] to assert a count and [`Opens::opened`] to assert an order.
    ///
    /// # Panics
    ///
    /// `present` panics for a watch created by [`Opens::of`]. `present` propagates panics from
    /// [`settled`] for either queue. A read that returns `WouldBlock` ends that drain normally.
    pub(crate) fn present(&mut self) -> Vec<String> {
        let group = self
            .owners
            .as_mut()
            .expect("Opens::of names no opener, so present needs a watch that Opens::own made");
        let (_, events) = settled(&mut self.queue, group);
        present_among(&events)
    }

    /// `counted` returns, for each file that this process opened at least once since the last
    /// read of the watch, the count that [`counted_among`] gives for this process's opens of it.
    /// It reads both queues as [`Opens::opened`] does, so a later read of any kind starts behind
    /// the same opens. [`counted_among`] subtracts the other processes' events of a name from
    /// the name's entries, with a minimum count of one. The result is the same for every order
    /// of each queue, also where [`Opens::opened`] panics over an undecided order or keeps an
    /// entry of another process. [`counted_among`] states where a count equals this process's
    /// opens and where it is above or below them. A key is a file's name as [`opened_in`] and
    /// [`owners_in`] decode it, so two names that decode to one string share one count. Use
    /// [`Opens::opened`] to assert an order.
    ///
    /// # Panics
    ///
    /// `counted` panics for a watch created by [`Opens::of`]. `counted` propagates panics from
    /// [`settled`] for either queue.
    pub(crate) fn counted(&mut self) -> BTreeMap<String, usize> {
        let group = self
            .owners
            .as_mut()
            .expect("Opens::of names no opener, so counted needs a watch that Opens::own made");
        let (names, events) = settled(&mut self.queue, group);
        counted_among(&names, &events)
    }
}

/// `settled` drains the inotify queue `queue` and then the fanotify group `group`, and repeats
/// both until a read of the group holds no event. It returns the names of the inotify queue's
/// `IN_OPEN` events and the group's events, each in queue order.
///
/// # Panics
///
/// `settled` panics where a read of either queue fails other than with `WouldBlock` or returns
/// no byte, where an event of either queue reports an overflow, where [`owners_in`] refuses an
/// event of the group, and where the group still holds an event at each pass for [`SETTLED`].
/// Each drain inside a pass ends at the queue's `WouldBlock`.
fn settled(queue: &mut File, group: &mut File) -> (Vec<String>, Vec<(String, bool)>) {
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits in pid_t");
    let (mut names, mut events) = (Vec::new(), Vec::new());
    let mut end = None;
    loop {
        let mut read = drained(queue, opened_in);
        // An event of a file's own watch carries no name.
        read.retain(|name| !name.is_empty());
        names.extend(read);
        let read = drained(group, |records| owners_in(records, own));
        if read.is_empty() {
            return (names, events);
        }
        events.extend(read);
        let now = Instant::now();
        assert!(
            now < *end.get_or_insert(now + SETTLED),
            "the group still holds an event at each read after {SETTLED:?}"
        );
    }
}

fn spelled(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte")
}

/// `watched` returns a non-blocking inotify queue that watches `directory` for `IN_OPEN`,
/// `IN_ACCESS`, `IN_CLOSE_NOWRITE` and the `further` events.
fn watched(directory: &Path, further: u32) -> File {
    // SAFETY: `inotify_init1` takes these flags by value and returns a new descriptor that the
    // caller owns.
    let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(queue >= 0, "inotify_init1: {}", io::Error::last_os_error());
    // SAFETY: `queue` is the open descriptor that `inotify_init1` returned, owned here alone.
    let queue = File::from(unsafe { OwnedFd::from_raw_fd(queue) });
    let events = libc::IN_OPEN | libc::IN_ACCESS | libc::IN_CLOSE_NOWRITE;
    watch(&queue, directory, events | further);
    queue
}

fn watch(queue: &File, path: &Path, events: u32) {
    let name = spelled(path);
    // SAFETY: `queue` is open, and `name` is a NUL-terminated string that outlives the call.
    let watch = unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), events) };
    assert!(
        watch >= 0,
        "inotify_add_watch: {}",
        io::Error::last_os_error()
    );
}

/// `drained` reads `queue` until a read returns `WouldBlock` and returns, in order, what `parsed`
/// gives for the bytes of each read.
///
/// # Panics
///
/// A read fails other than with `WouldBlock`, or returns no byte.
fn drained<T>(queue: &mut File, parsed: impl Fn(&[u8]) -> Vec<T>) -> Vec<T> {
    let mut found = Vec::new();
    let mut records = vec![0_u8; 1 << 16];
    loop {
        let read = match queue.read(&mut records) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return found,
            Err(error) => panic!("the watch's queue reads: {error}"),
        };
        assert!(read > 0, "the watch's queue ended");
        found.extend(parsed(&records[..read]));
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

fn bytes<const N: usize>(records: &[u8], at: usize) -> [u8; N] {
    records[at..at + N]
        .try_into()
        .expect("a field lies inside its record")
}

/// `owners_in` returns, in order, the name of each `FAN_OPEN` event of a file in `records`, the
/// bytes of one read from a fanotify group using `FAN_REPORT_DFID_NAME`, and whether the event's
/// process id is `own`.
///
/// # Panics
///
/// `owners_in` panics when an event's mask contains `FAN_Q_OVERFLOW`, indicating that the kernel
/// dropped events. It also panics when an event's version differs from
/// `FANOTIFY_METADATA_VERSION` or a `FAN_OPEN` event for a file lacks a
/// `FAN_EVENT_INFO_TYPE_DFID_NAME` record.
fn owners_in(records: &[u8], own: libc::pid_t) -> Vec<(String, bool)> {
    use libc::fanotify_event_metadata as Metadata;
    use std::mem::{offset_of, size_of};
    let (mut events, mut at) = (Vec::new(), 0);
    while at < records.len() {
        let length = u32::from_ne_bytes(bytes(records, at + offset_of!(Metadata, event_len)));
        let length = usize::try_from(length).expect("an event length fits in usize");
        let version = records[at + offset_of!(Metadata, vers)];
        let head = u16::from_ne_bytes(bytes(records, at + offset_of!(Metadata, metadata_len)));
        let mask = u64::from_ne_bytes(bytes(records, at + offset_of!(Metadata, mask)));
        let pid = libc::pid_t::from_ne_bytes(bytes(records, at + offset_of!(Metadata, pid)));
        assert!(
            usize::from(head) >= size_of::<Metadata>() && length >= usize::from(head),
            "an event of the group is at least as long as its metadata"
        );
        assert!(
            mask & libc::FAN_Q_OVERFLOW == 0,
            "the group's queue overflowed and dropped events"
        );
        assert_eq!(
            version,
            libc::FANOTIFY_METADATA_VERSION,
            "the group's events have the version this reader parses"
        );
        assert!(length >= usize::from(head) && at + length <= records.len());
        if mask & libc::FAN_OPEN != 0 && mask & libc::FAN_ONDIR == 0 {
            let (mut info, mut name) = (at + usize::from(head), None);
            while info < at + length {
                let size = usize::from(u16::from_ne_bytes(bytes(records, info + 2)));
                assert!(size > 0 && info + size <= at + length);
                if records[info] == libc::FAN_EVENT_INFO_TYPE_DFID_NAME {
                    // The record holds its header and file system id, then a file handle (two
                    // words and `handle_bytes` bytes), then the name and its NUL padding.
                    let handle = info + size_of::<libc::fanotify_event_info_fid>();
                    let handle_bytes = u32::from_ne_bytes(bytes(records, handle));
                    let start = handle + 8 + usize::try_from(handle_bytes).expect("a handle");
                    let padded = &records[start..info + size];
                    let end = padded.iter().position(|&byte| byte == 0);
                    let named = &padded[..end.unwrap_or(padded.len())];
                    name = Some(String::from_utf8_lossy(named).into_owned());
                }
                info += size;
            }
            events.push((name.expect("an open's event names its file"), pid == own));
        }
        at += length;
    }
    events
}

/// `own_among` returns the entries of `names` that `events` gives to this process. `names` holds
/// the opens of a directory's files by every process, in order. `events` holds a name with `true`
/// for this process and with `false` for another process, in the order of each process's first
/// open of the name.
///
/// `own_among` keeps only names with a `true` event, and every entry of a kept name without a
/// `false` event. The first event of a name fixes the place of the name's first entry among the
/// entries. For each `false` event of a kept name,
/// `own_among` takes as candidates the remaining entries of that name between the fixed places
/// around the event. Behind the name's `true` event it reserves the name's first remaining entry.
/// `own_among` skips the event if fewer than two entries of the name remain or the candidate set
/// is empty. Otherwise, it leaves out the first candidate or panics as described below.
///
/// # Panics
///
/// `own_among` panics where the order of this process's opens is undecided: behind the name's
/// `true` event, the candidates outnumber the `false` events of the name from this one to the next
/// fixed place, and an entry of another kept name remains between two candidates when
/// `own_among` checks them a second time, after its pass over the other events.
fn own_among(names: Vec<String>, events: &[(String, bool)]) -> Vec<String> {
    let own: HashSet<&str> = events
        .iter()
        .filter_map(|(name, mine)| mine.then_some(name.as_str()))
        .collect();
    let mut left_out: Vec<bool> = names
        .iter()
        .map(|name| !own.contains(name.as_str()))
        .collect();
    let mut fixed = HashSet::new();
    let places: Vec<Option<usize>> = events
        .iter()
        .map(|(name, _)| {
            let first = fixed.insert(name.as_str());
            first
                .then(|| names.iter().position(|entry| entry == name))
                .flatten()
        })
        .collect();
    let mut undecided = Vec::new();
    for second in [false, true] {
        let turn: Vec<usize> = match second {
            false => (0..events.len()).collect(),
            true => std::mem::take(&mut undecided),
        };
        for at in turn {
            let (name, mine) = &events[at];
            if *mine || !own.contains(name.as_str()) {
                continue;
            }
            let standing: Vec<usize> = (0..names.len())
                .filter(|&entry| names[entry] == *name && !left_out[entry])
                .collect();
            if standing.len() < 2 {
                continue;
            }
            let after = places[..at].iter().flatten().max();
            let before = places[at + 1..].iter().flatten().min();
            let within = |entry: &usize| {
                after.is_none_or(|after| after < entry)
                    && before.is_none_or(|before| entry < before)
            };
            let ahead = !events[..at]
                .iter()
                .any(|(other, mine)| *mine && other == name);
            let first = usize::from(!ahead);
            let candidates: Vec<usize> = standing[first..].iter().copied().filter(within).collect();
            let Some((&entry, &last)) = candidates.first().zip(candidates.last()) else {
                continue;
            };
            let next = places[at + 1..].iter().position(Option::is_some);
            let remaining = events[at..next.map_or(events.len(), |next| at + 1 + next)]
                .iter()
                .filter(|(other, mine)| !*mine && other == name)
                .count();
            let between = (entry..last).any(|other| !left_out[other] && names[other] != *name);
            if !ahead && candidates.len() > remaining && between {
                assert!(
                    !second,
                    "another process opened {name} between this process's opens of it and of \
                     another file, so the order of this process's opens is undecided"
                );
                undecided.push(at);
                continue;
            }
            left_out[entry] = true;
        }
    }
    let kept = names.into_iter().zip(left_out);
    kept.filter_map(|(name, out)| (!out).then_some(name))
        .collect()
}

/// `present_among` returns the sorted, distinct file names from `true` events. A `true` flag
/// marks an open by this process; `false` marks an open by another process.
fn present_among(events: &[(String, bool)]) -> Vec<String> {
    let own: BTreeSet<&str> = events
        .iter()
        .filter_map(|(name, mine)| mine.then_some(name.as_str()))
        .collect();
    own.into_iter().map(str::to_owned).collect()
}

/// `counted_among` returns each name that has a `true` event with the name's entries in `names`
/// less the name's `false` events, and at least one. `names` and `events` are the two lists of
/// one [`settled`] call, as [`own_among`] takes them. The count depends only on the two totals,
/// so it is the same for every order of `names` and every order of `events`.
///
/// The count equals this process's opens of a name where each open of the name, by this process
/// or another, has its own entry in `names` and each open of the name by another process has
/// its own `false` event in `events`. An open by another process that stands in the two lists
/// on opposite sides of an open of another file by this process still cancels out where it has
/// its own entry and its own `false` event.
///
/// The count is above this process's opens in two histories:
///
/// - One `false` event stands for several opens. Another process opens the name more than once
///   between two reads of the group, the group merges those opens into one event and `names`
///   holds an entry for each. The count is above by that process's opens beyond its first.
/// - An entry stands without its event. The kernel queues one open in the inotify queue and in
///   the group at two instants, and a [`settled`] call can end between them. The call whose
///   `names` holds another process's entry while another call's `events` holds the event
///   counts one above.
///
/// In two histories the subtraction gives less than this process's opens, and `counted_among`
/// then applies the minimum of one:
///
/// - An event stands without its entry. The call whose `events` holds another process's `false`
///   event while another call's `names` holds the entry subtracts an open that `names` lacks,
///   which gives one below.
/// - One entry stands for several opens. The inotify queue merges an `IN_OPEN` event into the
///   identical event that it queued just before, whichever process made each open. A file made
///   after [`Opens::own`] returned has the directory's watch alone, so each open of it that
///   directly follows another open of it in the queue shares the preceding entry, even when
///   this process made both. A file with a watch of its own has one entry for two opens of it
///   that start at the same instant, as [`Opens::own`] describes. The subtraction gives one
///   below for each open that shares an entry.
///
/// A `true` event shows one open by this process or more, so the count of its name is at least
/// one where the subtraction gives less.
fn counted_among(names: &[String], events: &[(String, bool)]) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = present_among(events)
        .into_iter()
        .map(|name| (name, 0))
        .collect();
    for name in names {
        if let Some(count) = counts.get_mut(name) {
            *count += 1;
        }
    }
    for (name, mine) in events {
        if let (false, Some(count)) = (*mine, counts.get_mut(name)) {
            *count = count.saturating_sub(1);
        }
    }
    for count in counts.values_mut() {
        *count = (*count).max(1);
    }
    counts
}

pub(crate) fn counts(named: &[(&str, usize)]) -> BTreeMap<String, usize> {
    named
        .iter()
        .map(|(name, count)| ((*name).to_owned(), *count))
        .collect()
}

#[cfg(test)]
#[path = "test_support_tests.rs"]
mod tests;
