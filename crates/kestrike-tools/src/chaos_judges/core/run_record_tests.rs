//! Opening validates the whole record. Reading a field materializes that field from the
//! captured bytes; a full read can still fail where a single-field read fits.

use super::{INVALID, RECORD_LEVELS, Record, Verdict, parse_within, unparsed};
use crate::json::{Text, Value};

#[test]
fn opening_checks_even_the_values_no_judge_requests() {
    for bytes in [
        br#"{"extension":[{"a":1,"\u0061":2}]}"#.as_slice(),
        br#"{"key":1,"key":2,"unread":[3,]}"#,
        br#"{"x":1,"x":2} extra"#,
        br#"{"unused":{"x":1,"x":2},}"#,
        br#"{"unused":["\u12xy"]}"#,
        b"{\"x\":false,}\xff",
    ] {
        let reference = parse_within(bytes, RECORD_LEVELS).expect_err("an invalid document");
        assert_eq!(
            Record::read(bytes.to_vec()).unwrap_err(),
            unparsed("run.json", &reference)
        );
    }
}

#[test]
fn every_key_remains_observable_and_a_second_field_read_borrows_the_first_value() {
    let bytes = br#"{"\ud800":["\udc00"],"extra":{"n":-0.0},"mode":"live"}"#;
    let record = Record::read(bytes.to_vec()).unwrap();
    let surrogate = Text::from_code_points([0xd800]).unwrap();
    let first = record.get(&surrogate).unwrap().unwrap();
    let Value::Array(items) = first else {
        panic!("the extension is a list")
    };
    assert_eq!(
        items,
        &[Value::String(Text::from_code_points([0xdc00]).unwrap())]
    );
    assert!(std::ptr::eq(
        first,
        record.get(&surrogate).unwrap().unwrap()
    ));
    assert_eq!(record.get(&Text::from("absent")), Ok(None));
    let Value::Object(expected) = parse_within(bytes, RECORD_LEVELS).unwrap() else {
        panic!("a record")
    };
    assert_eq!(*record.whole().unwrap(), expected);
}

#[test]
fn a_refused_whole_record_or_field_leaves_its_bytes_available_for_a_later_read() {
    let bytes = format!("{{\"many\":[{}0],\"small\":42}}", "1,".repeat(8192)).into_bytes();
    let record = Record::read(bytes).unwrap();
    let many = Text::from("many");
    let small = Text::from("small");
    let (one, field, whole) = crate::heap::limited(1 << 16, || {
        (
            record.get(&small).unwrap().cloned(),
            record.get(&many).map(drop),
            record.whole().map(drop),
        )
    });
    let fault = Verdict::new(super::INVALID, "judge fault: MemoryError: ");
    assert_eq!(one, Some(Value::Integer(42u64.into())));
    assert_eq!(field, Err(fault.clone()));
    assert_eq!(whole, Err(fault));
    assert!(matches!(record.get(&many).unwrap(), Some(Value::Array(items)) if items.len() == 8193));
    assert_eq!(
        record.whole().unwrap().get("many"),
        record.get(&many).unwrap()
    );
}

#[test]
fn a_record_of_arrays_opens_to_its_verdict_where_each_request_past_256_bytes_is_refused() {
    let nested =
        |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels)).into_bytes();
    let no_object = "run.json is not a JSON object";
    let unreadable = |words: &str| format!("run.json is unreadable: JSONDecodeError: {words}");
    // The innermost array of each nested text is empty, so `levels - 1` arrays take an entry.
    let rows = [
        (nested(1), 0, no_object.to_owned()),
        (nested(3), 0, no_object.to_owned()),
        (nested(4), 0, no_object.to_owned()),
        (nested(8), 1, no_object.to_owned()),
        (nested(RECORD_LEVELS - 1), 1, no_object.to_owned()),
        (b"[[[[1]]]]".to_vec(), 1, no_object.to_owned()),
        (
            b"[[[[?]]]]".to_vec(),
            1,
            unreadable("Expecting value: line 1 column 5 (char 4)"),
        ),
        (
            b"[[[[[1]]]]]x".to_vec(),
            1,
            unreadable("Extra data: line 1 column 12 (char 11)"),
        ),
    ];
    for (bytes, refused, detail) in rows {
        let shown = String::from_utf8_lossy(&bytes[..bytes.len().min(16)]).into_owned();
        let opened =
            crate::heap::refusals(|| crate::heap::limited(256, || Record::read(bytes).err()));
        assert_eq!(
            opened,
            (Some(Verdict::new(INVALID, detail.as_str())), refused),
            "{shown}: the verdict and the refused requests"
        );
    }
}

/// Each shallow record read starts with at most `STACK` bytes of stack. The
/// reads run in a child process, so a stack overflow terminates only the child.
#[cfg(target_os = "linux")]
mod short_stack {
    use std::collections::HashSet;
    use std::process::Command;

    use super::{INVALID, Record, Verdict};
    use crate::json::MAX_DEPTH;
    use crate::json::tests::on_small_stack;

    /// `ROLE` marks the child process that runs the reads.
    const ROLE: &str = "KESTRIKE_RUN_RECORD_SHORT_STACK";

    const STACK: usize = 32 << 10;

    /// An open object's entry in the scan of `decode` holds the object's name set and its first
    /// repeated name, so a frame of `MAX_DEPTH` entries takes at least `MAX_DEPTH * ENTRY` bytes.
    const ENTRY: usize = size_of::<HashSet<Vec<u32>>>() + size_of::<Option<Vec<u32>>>();

    const NO_OBJECT: &str = "run.json is not a JSON object";
    const TWICE: &str =
        "run.json is unreadable: ValueError: the member 'a' stands twice in one object";

    /// Each row holds a text, the request limit of its read in bytes, the number of requests the
    /// limit refuses, and the verdict's detail.
    const READS: [(&str, usize, usize, &str); 7] = [
        ("[]", usize::MAX, 0, NO_OBJECT),
        ("1", usize::MAX, 0, NO_OBJECT),
        ("[[1]]", usize::MAX, 0, NO_OBJECT),
        ("[[[[[1]]]]]", usize::MAX, 0, NO_OBJECT),
        ("[[[[[1]]]]]", 256, 1, NO_OBJECT),
        (r#"{"a":[[[[1]]]],"a":2}"#, usize::MAX, 0, TWICE),
        (r#"{"a":[[[[1]]]],"a":2}"#, 256, 1, TWICE),
    ];

    /// `guard_in_stack` returns `true` for a glibc release before 2.27, which reports a
    /// thread's guard as the lowest bytes of the thread's stack.
    fn guard_in_stack(release: &str) -> bool {
        let mut parts = release.split('.').map(str::parse::<u32>);
        let (Some(Ok(major)), Some(Ok(minor))) = (parts.next(), parts.next()) else {
            panic!("the C library names its release as MAJOR.MINOR: {release}")
        };
        (major, minor) < (2, 27)
    }

    #[cfg(target_env = "gnu")]
    fn release() -> String {
        // SAFETY: `gnu_get_libc_version` returns a NUL-terminated string that lives for the
        // process.
        let release = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
        release.to_string_lossy().into_owned()
    }

    /// The `2.27` value makes `stack_floor` use musl's reported stack base, which already lies
    /// above the guard.
    #[cfg(not(target_env = "gnu"))]
    fn release() -> String {
        "2.27".to_owned()
    }

    /// `stack_floor` returns the lowest address of the calling thread's stack above its guard.
    fn stack_floor() -> usize {
        let mut attributes = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
        let (mut floor, mut size, mut guard) = (std::ptr::null_mut(), 0, 0);
        // SAFETY: `pthread_getattr_np` initializes `attributes` when it returns 0, which the
        // assertion requires before `pthread_attr_getstack` and `pthread_attr_getguardsize`
        // read them and `pthread_attr_destroy` releases them. `floor`, `size` and `guard` are
        // valid for one write each.
        unsafe {
            let own = libc::pthread_self();
            assert_eq!(libc::pthread_getattr_np(own, attributes.as_mut_ptr()), 0);
            let read =
                libc::pthread_attr_getstack(attributes.as_ptr(), &raw mut floor, &raw mut size);
            let guarded = libc::pthread_attr_getguardsize(attributes.as_ptr(), &raw mut guard);
            libc::pthread_attr_destroy(attributes.as_mut_ptr());
            assert_eq!(
                (read, guarded),
                (0, 0),
                "the thread's stack and guard are read"
            );
        }
        match guard_in_stack(&release()) {
            true => floor
                .addr()
                .checked_add(guard)
                .expect("the guard ends in memory"),
            false => floor.addr(),
        }
    }

    /// `below` limits the stack available to `work` to at most `ceiling - stack_floor()` bytes.
    #[inline(never)]
    fn below(ceiling: usize, work: &mut dyn FnMut()) {
        let mark = 0_u8;
        if std::hint::black_box(&raw const mark).addr() > ceiling {
            below(ceiling, work);
        } else {
            work();
        }
        // Reading the local after the recursive call keeps each caller's frame live.
        std::hint::black_box(mark);
    }

    /// `refused_within` reads `bytes` on a separate thread with at most `left` bytes of
    /// available stack and refuses each request larger than `limit` bytes. It returns the
    /// read's verdict and the number of refused requests. A read that needs more stack ends
    /// the executable with a stack overflow.
    fn refused_within(left: usize, limit: usize, mut bytes: Vec<u8>) -> (Option<Verdict>, usize) {
        on_small_stack(|| {
            let mut found = (None, 0);
            let mut read = || {
                let bytes = std::mem::take(&mut bytes);
                found = crate::heap::refusals(|| {
                    crate::heap::limited(limit, || Record::read(bytes).err())
                });
            };
            let ceiling = stack_floor()
                .checked_add(left)
                .expect("the stack ends in memory");
            below(ceiling, &mut read);
            found
        })
    }

    /// `room_within` gives the bytes of stack between the stack's floor and a local of the work
    /// that `below` runs on a separate thread with at most `left` bytes of available stack.
    fn room_within(left: usize) -> usize {
        on_small_stack(|| {
            let floor = stack_floor();
            let mut room = 0;
            let mut measure = || {
                let mark = 0_u8;
                let at = std::hint::black_box(&raw const mark).addr();
                room = at
                    .checked_sub(floor)
                    .expect("the local stands above the floor");
            };
            let ceiling = floor.checked_add(left).expect("the stack ends in memory");
            below(ceiling, &mut measure);
            room
        })
    }

    #[test]
    fn a_frame_of_max_depth_entries_exceeds_the_stack_of_a_read_within_the_budget() {
        let (room, frame) = (room_within(STACK), MAX_DEPTH * ENTRY);
        assert!(
            room <= STACK,
            "{room} bytes of stack within a budget of {STACK}"
        );
        assert!(
            room < frame,
            "{room} bytes of stack hold a frame of {MAX_DEPTH} entries of {ENTRY} bytes"
        );
    }

    #[test]
    fn a_shallow_record_opens_to_its_verdict_on_a_short_stack() {
        if crate::restart::started_again(ROLE).is_none() {
            crate::restart::rerun(
                Command::new(std::env::current_exe().expect("the test executable is named")),
                module_path!(),
                "a_shallow_record_opens_to_its_verdict_on_a_short_stack",
                ROLE,
            );
            return;
        }
        for (text, limit, refused, detail) in READS {
            assert_eq!(
                refused_within(STACK, limit, text.as_bytes().to_vec()),
                (Some(Verdict::new(INVALID, detail)), refused),
                "{text} with {STACK} bytes of stack and each request above {limit} bytes refused"
            );
        }
    }

    #[test]
    fn a_release_before_2_27_counts_the_guard_in_the_stack() {
        let rows = [
            ("2.17", true),
            ("2.26", true),
            ("2.27", false),
            ("2.34", false),
            ("2.39.9000", false),
            ("3.0", false),
        ];
        for (release, inside) in rows {
            assert_eq!(guard_in_stack(release), inside, "{release}");
        }
        assert!(!release().is_empty());
    }
}
