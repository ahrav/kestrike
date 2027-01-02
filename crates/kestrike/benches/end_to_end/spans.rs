//! The hosted handle's two calls behind the seam's two reads of the counters: the read that
//! opens a span of the polling thread's turns is `Handle::counters_opening`, and the read that
//! ends one is `Handle::counters_closing`. The program's side of the seam takes this file as a
//! module and calls the two for its `opening()` and its `closing()`. A case of the library
//! takes the same file by a `path` attribute and calls the two over a handle whose turns it
//! makes, so the calls that the case holds are the calls that the program ships. A module that
//! takes the file names `Counters` and `Handle` of the hosted client in its own scope.

/// The seam's opening read: one call of `Handle::counters_opening`.
pub(crate) fn opening(handle: &super::Handle) -> super::Counters {
    handle.counters_opening()
}

/// The seam's closing read: one call of `Handle::counters_closing`.
pub(crate) fn closing(handle: &super::Handle) -> super::Counters {
    handle.counters_closing()
}
