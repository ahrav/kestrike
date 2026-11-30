//! [`exceedance`] computes a normal tail using the C library's `erf`; [`square`] uses its `pow`.

// SAFETY: both declarations match the C library's signatures, and both functions accept every `f64`
// value, so a call with any arguments is sound.
unsafe extern "C" {
    safe fn erf(x: f64) -> f64;
    safe fn pow(x: f64, y: f64) -> f64;
}

/// The exponent [`square`] reads by a volatile load, so the compiler keeps the call to `pow` where a
/// constant exponent of 2 lets it emit a product.
static TWO: f64 = 2.0;

pub(super) fn power(x: f64, y: f64) -> f64 {
    pow(x, y)
}

/// The square of `x` by `pow` of `|x|` and 2.0, the value Python's float power gives for the exponent 2;
/// an infinity for a finite `x` is the overflow Python raises.
#[expect(dead_code)]
pub(super) fn square(x: f64) -> f64 {
    // SAFETY: `TWO` is a live, aligned and initialized `f64` static, and no code writes it.
    let two = unsafe { std::ptr::read_volatile(&raw const TWO) };
    power(x.abs(), two)
}

fn cdf(x: f64) -> f64 {
    let (mean, deviation) = (0.0, 1.0);
    0.5 * (1.0 + erf((x - mean) / (deviation * 2.0f64.sqrt())))
}

pub fn exceedance(s: f64, tolerance: f64) -> f64 {
    if s == 0.0 {
        0.0
    } else {
        1.0 - cdf(tolerance / s)
    }
}
