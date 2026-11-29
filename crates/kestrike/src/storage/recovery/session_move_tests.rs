//! A `Session` is neither `Clone` nor `Copy`, so it moves into one serving authority.
//!
//! The tests read the fact from trait resolution, through constants that compile whichever way it falls.
//! `Probe<T>` has an inherent constant under `T: Clone` (and one under `T: Copy`) with the value `true`, and
//! the blanket trait `Absent` gives every `Probe<T>` constants of the same names with the value `false`. For
//! a concrete `T` the compiler selects the inherent constant when its bound holds and the trait's otherwise,
//! so the constant is the compiled program's answer to "does `T` implement the trait". A `Session` that
//! gains `Clone` turns the first test's observed value; the test still builds, so it fails as a test.

use std::marker::PhantomData;

use super::{Session, SessionRefusal};

/// Names a type for the constants below; holds no value of it.
struct Probe<T>(PhantomData<T>);

/// The answers for a type whose bound does not hold.
trait Absent {
    const CLONE: bool = false;
    const COPY: bool = false;
}

impl<T> Absent for Probe<T> {}

impl<T: Clone> Probe<T> {
    const CLONE: bool = true;
}

impl<T: Copy> Probe<T> {
    const COPY: bool = true;
}

/// A type that is `Clone` and not `Copy`, the shape a derived `Clone` would give `Session`.
#[derive(Clone)]
struct CloneOnly;

/// A type with neither impl, for the probe's `false` answers apart from `Session`.
struct Neither;

/// What trait resolution selected for one type: (`Clone`, `Copy`).
type Observed = (bool, bool);

const SESSION: Observed = (Probe::<Session>::CLONE, Probe::<Session>::COPY);
const REFUSAL: Observed = (
    Probe::<SessionRefusal>::CLONE,
    Probe::<SessionRefusal>::COPY,
);
const CLONE_ONLY: Observed = (Probe::<CloneOnly>::CLONE, Probe::<CloneOnly>::COPY);
const NEITHER: Observed = (Probe::<Neither>::CLONE, Probe::<Neither>::COPY);

/// `Session` implements neither `Clone` nor `Copy`.
#[test]
fn a_session_implements_neither_clone_nor_copy() {
    let observed = std::hint::black_box(SESSION);
    assert_eq!(
        observed,
        (false, false),
        "trait resolution finds (Clone, Copy) = {observed:?} for Session; a Session must be neither, so one activated session cannot become two"
    );
}

/// The control: the same probe answers `true` where the impls exist, and tells `Clone` from `Copy`. Without it a
/// probe that always selected the trait's `false` would pass the test above for any `Session`.
#[test]
fn the_probe_reads_true_for_the_types_that_implement_the_traits() {
    let observed = std::hint::black_box([REFUSAL, CLONE_ONLY, NEITHER]);
    assert_eq!(
        observed,
        [(true, true), (true, false), (false, false)],
        "(Clone, Copy) for SessionRefusal, a Clone-only type and a type with neither"
    );
    // The probes name the types only; these uses keep the control types' values and impls live.
    let refusal = SessionRefusal::GenerationExhausted;
    let copied = refusal;
    assert_eq!(refusal, copied);
    let CloneOnly = CloneOnly.clone();
    let Neither = Neither;
}
