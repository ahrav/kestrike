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
    for levels in [1, 3, 4, 8, RECORD_LEVELS - 1] {
        let bytes = nested(levels);
        let opened = crate::heap::limited(256, || Record::read(bytes).err());
        assert_eq!(
            opened,
            Some(Verdict::new(INVALID, "run.json is not a JSON object")),
            "{levels} arrays"
        );
    }
}

/// A shallow record that is no object is read with a stated number of bytes of stack. The reads
/// run in the test executable started again, where a stack overflow ends that child alone.
#[cfg(target_os = "linux")]
mod short_stack {
    use std::process::{Command, Stdio};

    use super::{INVALID, Record, Verdict};
    use crate::json::tests::on_small_stack;

    /// The environment variable under which the test executable, started again, runs the reads
    /// of [`role_of_the_reads_on_a_short_stack`].
    const ROLE: &str = "KESTRIKE_RUN_RECORD_SHORT_STACK";

    /// Each text with the bytes of stack its read is given and the bytes above which each
    /// request of the read is refused. Under the plain dev profile on AArch64 the first four
    /// reads take 5.1, 5.1, 5.9 and 6.7 KiB of their stack, the fourth with two of its open
    /// arrays on the heap. The fifth is refused the place for those two, 288 bytes, and takes
    /// 10.5 KiB with a call for each array. Each read takes less under the workspace lane's
    /// profile values.
    const READS: [(&str, usize, usize); 5] = [
        ("[]", 6_144, usize::MAX),
        ("1", 6_144, usize::MAX),
        ("[[1]]", 8_448, usize::MAX),
        ("[[[[[1]]]]]", 11_776, usize::MAX),
        ("[[[[[1]]]]]", 11_776, 256),
    ];

    /// The lowest address of the calling thread's stack.
    fn stack_floor() -> usize {
        let mut attributes = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
        let (mut floor, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: `pthread_getattr_np` initializes `attributes` when it returns 0, which the
        // assertion requires before `pthread_attr_getstack` reads them and
        // `pthread_attr_destroy` releases them. `floor` and `size` are valid for one write each.
        unsafe {
            let own = libc::pthread_self();
            assert_eq!(libc::pthread_getattr_np(own, attributes.as_mut_ptr()), 0);
            let read =
                libc::pthread_attr_getstack(attributes.as_ptr(), &raw mut floor, &raw mut size);
            libc::pthread_attr_destroy(attributes.as_mut_ptr());
            assert_eq!(read, 0, "the thread's stack is read");
        }
        floor.addr()
    }

    /// `below` calls itself until a local of its frame stands at or below `ceiling`, and runs
    /// `work` there: the work has less stack than `ceiling` stands above the stack's floor.
    #[inline(never)]
    fn below(ceiling: usize, work: &mut dyn FnMut()) {
        let mark = 0_u8;
        if std::hint::black_box(&raw const mark).addr() > ceiling {
            below(ceiling, work);
        } else {
            work();
        }
        // The frame is read behind the call, so each call keeps a frame of its own.
        std::hint::black_box(mark);
    }

    /// The verdict with which a read of `bytes` is refused on a thread of its own, the read
    /// started with at most `left` bytes of stack and each of its requests above `limit` bytes
    /// refused: both bounds hold on the one thread that reads. A read that needs more stack ends
    /// the executable with a stack overflow.
    fn refused_within(left: usize, limit: usize, mut bytes: Vec<u8>) -> Option<Verdict> {
        on_small_stack(|| {
            let mut refused = None;
            let mut read = || {
                let bytes = std::mem::take(&mut bytes);
                refused = crate::heap::limited(limit, || Record::read(bytes).err());
            };
            below(stack_floor() + left, &mut read);
            refused
        })
    }

    /// With [`ROLE`] set, each text of [`READS`] is read with its bytes of stack under its
    /// limit on a request.
    #[test]
    fn role_of_the_reads_on_a_short_stack() {
        if std::env::var_os(ROLE).is_none() {
            return;
        }
        for (text, left, limit) in READS {
            assert_eq!(
                refused_within(left, limit, text.as_bytes().to_vec()),
                Some(Verdict::new(INVALID, "run.json is not a JSON object")),
                "{text} with {left} bytes of stack and each request above {limit} bytes refused"
            );
        }
    }

    #[test]
    fn a_shallow_record_that_is_no_object_opens_to_its_verdict_on_a_short_stack() {
        let child = Command::new(std::env::current_exe().expect("the test executable is named"))
            .args([
                "--exact",
                "chaos_judges::core::evidence::run_record::tests::short_stack::role_of_the_reads_on_a_short_stack",
                "--test-threads=1",
            ])
            .env(ROLE, "1")
            .stdin(Stdio::null())
            .output()
            .expect("the role starts");
        let said = String::from_utf8_lossy(&child.stdout) + String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && said.contains("1 passed"),
            "each read gives its verdict within its bytes of stack and its limit on a request: \
             {:?}: {said}",
            child.status
        );
    }
}
