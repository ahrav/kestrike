use std::io;
use std::time::{Duration, Instant};

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
compile_error!("the driver runs on 64-bit Linux, where a timespec holds two 64-bit integers");

const PROCESS_CPUTIME: i32 = 2;

pub(crate) const MAX_FACTOR: f64 = 1.0;

#[repr(C)]
struct Timespec {
    seconds: i64,
    nanoseconds: i64,
}

unsafe extern "C" {
    fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
}

pub(crate) fn processor_ns() -> io::Result<u64> {
    let mut time = Timespec {
        seconds: 0,
        nanoseconds: 0,
    };
    // SAFETY: `time` is a live timespec of the 64-bit Linux ABI that this call alone borrows.
    // `clock_gettime` confines writes through its output pointer to `time`.
    if unsafe { clock_gettime(PROCESS_CPUTIME, &mut time) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let seconds = u64::try_from(time.seconds).ok();
    let nanoseconds = u64::try_from(time.nanoseconds).ok();
    (seconds.zip(nanoseconds))
        .and_then(|(seconds, nanoseconds)| {
            seconds.checked_mul(1_000_000_000)?.checked_add(nanoseconds)
        })
        .ok_or_else(|| io::Error::other("the processor time is negative or passes 64 bits"))
}

pub(crate) fn factor(text: &str) -> Result<f64, String> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let read = (digits(whole) && digits(fraction)).then(|| text.parse::<f64>().ok());
    match read.flatten() {
        Some(factor) if factor > 0.0 && factor <= MAX_FACTOR => Ok(factor),
        _ => Err(format!(
            "CAMPAIGN_SLOW holds {text:?}, which is no decimal number above 0 and at most {MAX_FACTOR}"
        )),
    }
}

pub(crate) fn stretch_ns(busy_ns: u64, factor: f64) -> Option<u64> {
    let stretch = (busy_ns as f64 * factor).ceil();
    (1.0..9.0e18).contains(&stretch).then_some(stretch as u64)
}

pub(crate) fn patience(stretch_ns: u64) -> Duration {
    Duration::from_nanos(stretch_ns)
        .saturating_mul(10)
        .saturating_add(Duration::from_secs(60))
}

pub(crate) fn spent(
    stretch_ns: u64,
    patience: Duration,
    clock: &mut impl FnMut() -> io::Result<u64>,
) -> Result<u64, String> {
    let mut read =
        || clock().map_err(|error| format!("the processor time cannot be read: {error}"));
    let begun = read()?;
    let deadline = Instant::now().checked_add(patience);
    let deadline = deadline.ok_or("the stretch's deadline passes the clock's range")?;
    loop {
        for _ in 0..1024 {
            std::hint::spin_loop();
        }
        let spent = read()?.checked_sub(begun);
        let spent = spent.ok_or("the processor time fell during the stretch")?;
        if spent >= stretch_ns {
            return Ok(spent);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{spent} of the stretch's {stretch_ns} ns of processor time were spent in {} seconds",
                patience.as_secs()
            ));
        }
    }
}
