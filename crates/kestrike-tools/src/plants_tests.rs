//! The record's value tests: `natural` holds for a JSON integer of at least its bound, and a boolean or a
//! float is none; `count` holds for a positive integer; `text` holds for a string with a code point outside
//! the whitespace `str.isspace` takes. The status readers `unlisted_replay` and `held_suspects` on the
//! statuses the judgment cannot reach. `Opens`, the watch by which the tests of this library's children
//! see a start. A case calls `sizable` ahead of its first write with the largest length it requires,
//! since SIGXFSZ ends the whole test process; the case uses `crate::fixtures::fits` for lengths it may
//! skip.

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::Path;

use crate::json::{Value, parse};
use crate::plants::values::{count, natural, text};

/// `Opens` holds a fanotify group with one mark, on the file that a path names when the mark is
/// added. The group reports opens of that file for execution (`FAN_OPEN_EXEC`) by any process: an
/// `execve` of the file, also one that then fails with `ENOEXEC`, an `execveat` of a descriptor of
/// it, and an `execve` of a script whose `#!` line names the file as its interpreter. The start of
/// a child returns only after its `execve`, so the queue shows a start of the file, also the start
/// of a child that a signal kills before it runs an instruction.
///
/// The kind of open alone decides whether the group queues an event. An open for reading, for
/// writing or with `O_PATH` leaves the queue unchanged, by this process and by a process that holds
/// `CAP_DAC_READ_SEARCH`, and so does a shell that reads the file as its script. A process that
/// starts the file queues an event, so a case that asserts an empty queue needs a host where no
/// other process starts its program. The mark stays with the original file when another file
/// replaces it at the path.
pub(super) struct Opens(File);

const NEEDS: &str =
    "docs/agents/ci.md states what a host needs for the cases that watch for a start";

impl Opens {
    /// `of` makes the group with `FAN_REPORT_FID`, the form a process without `CAP_SYS_ADMIN` may
    /// make from Linux 5.13 on, and marks `path` for `FAN_OPEN_EXEC`, which exists from Linux 5.0.
    ///
    /// # Panics
    ///
    /// `of` panics with the call's name and its error where `fanotify_init` or `fanotify_mark`
    /// fails. A seccomp filter can deny `fanotify_init`. A kernel before Linux 5.13 denies
    /// `fanotify_init` to a process without `CAP_SYS_ADMIN`, and `fanotify_init` fails with
    /// `EMFILE` where the user holds `fs.fanotify.max_user_groups` groups. `fanotify_mark` fails
    /// where the file system of `path` gives no file handle for it.
    pub(super) fn of(path: &Path) -> Self {
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).expect("a name");
        let flags =
            libc::FAN_CLASS_NOTIF | libc::FAN_REPORT_FID | libc::FAN_CLOEXEC | libc::FAN_NONBLOCK;
        // SAFETY: `fanotify_init` takes both flag words by value and returns a new descriptor.
        let group = unsafe { libc::fanotify_init(flags, 0) };
        assert!(
            group >= 0,
            "fanotify_init: {} ({NEEDS})",
            std::io::Error::last_os_error()
        );
        // SAFETY: `group` is an open descriptor that this value alone owns.
        let group = unsafe { File::from_raw_fd(group) };
        // SAFETY: `group` is open and `name` is a NUL-terminated path that outlives the call.
        let marked = unsafe {
            libc::fanotify_mark(
                group.as_raw_fd(),
                libc::FAN_MARK_ADD,
                libc::FAN_OPEN_EXEC,
                libc::AT_FDCWD,
                name.as_ptr(),
            )
        };
        assert!(
            marked == 0,
            "fanotify_mark: {} for {} ({NEEDS})",
            std::io::Error::last_os_error(),
            path.display()
        );
        Self(group)
    }

    /// `inert` writes at `path` a program that exits 0 with no output and watches it.
    pub(super) fn inert(path: &Path) -> Self {
        crate::fixtures::tests::script(path, "#!/bin/true\n");
        Self::of(path)
    }

    /// `any` takes the queued events and holds when one of them is an open for execution. It
    /// returns that result when a read gives `WouldBlock`.
    ///
    /// # Panics
    ///
    /// `any` panics if a read returns zero bytes or another error, if an event has another
    /// metadata version than `FANOTIFY_METADATA_VERSION`, if an event is shorter than its metadata
    /// header or extends past the bytes read, or if the queue reports an overflow. The panic fails
    /// the calling case: a dropped event invalidates any inference of absence.
    pub(super) fn any(&self) -> bool {
        use libc::fanotify_event_metadata as Metadata;
        use std::mem::{offset_of, size_of};
        let (mut records, mut started) = ([0_u8; 4096], false);
        loop {
            let read = match (&self.0).read(&mut records) {
                Ok(0) => panic!("a read of the queue takes an event or fails"),
                Ok(read) => read,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return started,
                Err(error) => panic!("the queue is read: {error}"),
            };
            let mut events = &records[..read];
            while !events.is_empty() {
                assert!(
                    events.len() >= size_of::<Metadata>(),
                    "an event's metadata is whole"
                );
                let length = u32::from_ne_bytes(field(events, offset_of!(Metadata, event_len)));
                let length = usize::try_from(length).expect("an event length fits usize");
                let mask = u64::from_ne_bytes(field(events, offset_of!(Metadata, mask)));
                assert_eq!(
                    events[offset_of!(Metadata, vers)],
                    libc::FANOTIFY_METADATA_VERSION,
                    "the group's events have the version this reader parses"
                );
                assert!(
                    (size_of::<Metadata>()..=events.len()).contains(&length),
                    "an event lies inside the bytes read"
                );
                assert!(
                    mask & libc::FAN_Q_OVERFLOW == 0,
                    "the group's queue overflowed and dropped an event"
                );
                started |= mask & libc::FAN_OPEN_EXEC != 0;
                events = &events[length..];
            }
        }
    }
}

fn field<const N: usize>(event: &[u8], at: usize) -> [u8; N] {
    event[at..at + N]
        .try_into()
        .expect("a field lies inside its event's metadata")
}

/// The child opens the file for reading in a process other than the one that holds the watch.
pub(super) fn read_elsewhere(path: &Path) -> Vec<u8> {
    let read = std::process::Command::new("cat")
        .arg(path)
        .output()
        .expect("`cat` starts");
    assert!(read.status.success(), "`cat` reads the file: {read:?}");
    read.stdout
}

fn value(json: &str) -> Value {
    parse(json).expect("a JSON value")
}

/// `sizable` returns when `len` fits `usize` and the soft file size limit admits a file of `len`
/// bytes at the call. Sizing a file past that limit raises SIGXFSZ, whose default action ends the
/// whole test process.
///
/// # Panics
///
/// `sizable` panics, which fails the calling case alone, when [`crate::fixtures::fits`] refuses
/// `len`: the soft limit is below `len`, or its read failed. The panic then gives `len` and the
/// soft limit that a second read returns. `sizable` also panics when `len` exceeds `usize::MAX` or
/// that second read fails.
pub(super) fn sizable(len: u64) {
    let length = usize::try_from(len).expect("a file's length fits usize");
    if crate::fixtures::fits(length).is_ok() {
        return;
    }
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
    assert_eq!(read, 0, "the file size limit reads");
    panic!(
        "the case sizes a file to {len} bytes and the soft file size limit (RLIMIT_FSIZE) is {} bytes",
        limit.rlim_cur
    );
}

#[test]
fn natural_and_count_take_integers_alone() {
    let rows: &[(&str, u64, bool, bool)] = &[
        ("0", 0, true, false),
        ("1", 0, true, true),
        ("-1", 0, false, false),
        ("1.0", 0, false, false),
        ("true", 0, false, false),
        ("\"1\"", 0, false, false),
        ("null", 0, false, false),
        ("5", 6, false, true),
        ("6", 6, true, true),
        ("123456789012345678901234567890", 6, true, true),
    ];
    for &(json, least, holds, counted) in rows {
        assert_eq!(
            natural(&value(json), least),
            holds,
            "natural({json}, {least})"
        );
        assert_eq!(count(&value(json)), counted, "count({json})");
    }
}

#[test]
fn text_is_a_string_with_a_code_point_outside_the_whitespace() {
    let rows: &[(&str, bool)] = &[
        ("\"a\"", true),
        ("\" a \"", true),
        ("\"\"", false),
        ("\" \\t\\n\"", false),
        ("\"\\u001c\\u00a0\\u3000\"", false),
        ("\"\\u200b\"", true),
        ("\"\\udc80\"", true),
        ("1", false),
        ("[\"a\"]", false),
    ];
    for &(json, holds) in rows {
        assert_eq!(text(&value(json)), holds, "text({json})");
    }
}

/// `unlisted_replay` on a status and the lines of each profile and key: every reason it gives, in its
/// order of checks, and `None` where the status accounts for every suspect of the profile. A truthy
/// `profiles` of another shape and a sum by key of more digits than an integer holds are the run's
/// failure, and a total of another number type than an integer reads as unequal to the sum by key.
#[test]
fn a_status_may_hide_a_differing_replay_for_each_of_its_reasons() {
    use std::collections::BTreeMap;

    use crate::plants::status::unlisted_replay;
    use crate::text::Text;

    let named = "`campaign sweep-status` names no profile smoke";
    let no_keys = "`campaign sweep-status` gives smoke no count of its suspects by key";
    const NINES: &str = "two keys of the most nines an integer holds";
    type Lines = &'static [(&'static str, &'static str, usize)];
    type Reason = Result<Option<&'static str>, &'static str>;
    let rows: &[(&str, Lines, Reason)] = &[
        (r#"{"profiles": {}}"#, &[], Ok(Some(named))),
        (r#"{"profiles": null}"#, &[], Ok(Some(named))),
        (r#"{"profiles": []}"#, &[], Ok(Some(named))),
        (r#"{"profiles": {"smoke": [1]}}"#, &[], Ok(Some(named))),
        (
            r#"{"profiles": {"smoke": {"suspects": 1}}}"#,
            &[],
            Ok(Some(no_keys)),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 1, "suspect_keys": []}}}"#,
            &[],
            Ok(Some(no_keys)),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 1, "suspect_keys": {"a": 1.0}}}}"#,
            &[],
            Ok(Some(no_keys)),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 1.0, "suspect_keys": {"a": 1}}}}"#,
            &[],
            Ok(Some(
                "`campaign sweep-status` counts 1.0 suspects of smoke and 1 by key",
            )),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": null, "suspect_keys": {}}}}"#,
            &[],
            Ok(Some(
                "`campaign sweep-status` counts None suspects of smoke and 0 by key",
            )),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 3, "suspect_keys": {"b": 1, "a": 2}}}}"#,
            &[("smoke", "b", 2), ("smoke", "a", 3)],
            Ok(Some(
                "`suspects.jsonl` lists 3 suspects of smoke under `a` and `campaign sweep-status` counts 2",
            )),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 3, "suspect_keys": {"b": 1, "a": 2}}}}"#,
            &[("smoke", "a", 2), ("other-p", "z", 9)],
            Ok(None),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 3, "suspect_keys": {"replay differs: z": 1, "other": 2}}}}"#,
            &[("smoke", "other", 1)],
            Ok(Some(
                "`campaign sweep-status` counts 2 suspects of smoke under `other` and `suspects.jsonl` lists 1",
            )),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 3, "suspect_keys": {"replay differs: z": 1, "other": 2}}}}"#,
            &[("smoke", "other", 2), ("smoke", "replay differs: z", 1)],
            Ok(None),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 1, "suspect_keys": {"replay differs": 1}}}}"#,
            &[],
            Ok(None),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 1, "suspect_keys": {"b": 1}}}}"#,
            &[("smoke", "a", 1)],
            Ok(Some(
                "`suspects.jsonl` lists 1 suspects of smoke under `a` and `campaign sweep-status` counts 0",
            )),
        ),
        (
            r#"{"profiles": {"smoke": {"suspects": 3, "suspect_keys": {"a": 1, "other": 2}}}}"#,
            &[("smoke", "a", 2)],
            Ok(Some(
                "`suspects.jsonl` lists 2 suspects of smoke under `a` and `campaign sweep-status` counts 1",
            )),
        ),
        (
            r#"{"profiles": [1]}"#,
            &[],
            Err("the run failed: `campaign sweep-status` profiles is no object"),
        ),
        (
            NINES,
            &[],
            Err(
                "the run failed: the sum of the suspects by key has more digits than an integer holds",
            ),
        ),
    ];
    for (status, shown, expected) in rows {
        let status = if *status == NINES {
            let nines = "9".repeat(crate::json::MAX_INTEGER_DIGITS);
            format!(
                r#"{{"profiles": {{"smoke": {{"suspects": 1, "suspect_keys": {{"a": {nines}, "b": {nines}}}}}}}}}"#
            )
        } else {
            (*status).to_owned()
        };
        let Value::Object(status) = value(&status) else {
            panic!("an object");
        };
        let shown: BTreeMap<(Text, Text), usize> = shown
            .iter()
            .map(|&(profile, key, lines)| ((Text::from(profile), Text::from(key)), lines))
            .collect();
        let got = unlisted_replay(&status, &Text::from("smoke"), &shown);
        let got = got
            .map(|reason| reason.map(|reason| reason.to_string()))
            .map_err(|ending| ending.reason().to_string());
        let expected = expected
            .map(|reason| reason.map(str::to_owned))
            .map_err(str::to_owned);
        assert_eq!(got, expected, "{status:?} {shown:?}");
    }
}

/// A status with no object of profiles names none, whatever stands in its place.
#[test]
fn a_status_without_profiles_names_none() {
    use crate::plants::status::held_suspects;
    use crate::plants::verdict::Kind;

    for status in [r#"{}"#, r#"{"profiles": null}"#, r#"{"profiles": []}"#] {
        let Value::Object(status) = value(status) else {
            panic!("an object");
        };
        let refused = held_suspects(&status).expect_err("no profiles");
        assert_eq!(refused.kind(), Kind::Plain);
        assert_eq!(
            refused.reason().to_string(),
            "`campaign sweep-status` names no profiles"
        );
    }
}
