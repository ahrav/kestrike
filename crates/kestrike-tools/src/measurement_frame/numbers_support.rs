use crate::json::Value;
use crate::measurement_frame::test_support::{items, members};

/// How a case compares a recorded value of `tolerance_of` with the value of the running host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    Bits,
    OneUnit,
}

pub(crate) const ONE_UNIT: u64 = 1;

pub(crate) fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text of UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

pub(crate) fn comparison(first: &Value) -> Comparison {
    let recorded = members(first);
    let machine = word(recorded.get("machine").expect("the machine is recorded"));
    let library = items(recorded.get("libc").expect("the C library is recorded"));
    let [name, release] = library else {
        panic!("the C library is a name and a release, not {library:?}");
    };
    let (name, release) = (word(name), word(release));
    assert!(
        !machine.is_empty() && !name.is_empty() && !release.is_empty(),
        "the recording names its machine, C library and release, not {first:?}"
    );
    if machine == std::env::consts::ARCH && name == "glibc" && running(release) {
        Comparison::Bits
    } else {
        Comparison::OneUnit
    }
}

#[cfg(target_env = "gnu")]
pub(crate) fn release() -> Option<&'static [u8]> {
    // SAFETY: `gnu_get_libc_version` has no precondition and returns a pointer to a static
    // NUL-terminated string, which `CStr::from_ptr` may read for the process's life.
    let running = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
    Some(running.to_bytes())
}

#[cfg(not(target_env = "gnu"))]
pub(crate) fn release() -> Option<&'static [u8]> {
    None
}

fn running(release_of_record: &str) -> bool {
    release() == Some(release_of_record.as_bytes())
}

fn tolerance(bits: u64) -> bool {
    let x = f64::from_bits(bits);
    x.is_finite() && x > 0.0
}

pub(crate) fn meets(expected: Option<u64>, got: Option<f64>, arm: Comparison) -> bool {
    match (expected, got.map(f64::to_bits), arm) {
        (Some(expected), Some(got), Comparison::OneUnit)
            if tolerance(expected) && tolerance(got) =>
        {
            expected.abs_diff(got) <= ONE_UNIT
        }
        (expected, got, _) => expected == got,
    }
}

pub(crate) fn fewest(tail: f64) -> u64 {
    assert!(
        tail.is_finite() && tail > 0.0,
        "the tail {tail} is a positive finite number"
    );
    (1..4097)
        .find(|&n| (0..n).fold(1.0f64, |power, _| power / 2.0) <= tail)
        .expect("a count to 4096 serves")
}
