//! The line a `run` writes first where its hard core limit stays at zero, and the read of this process's own
//! hard limit, for the test targets that compare a child's standard error whole.

/// A `run` writes this line first when its hard core limit stays at zero.
pub const CORE_AT_ZERO: &str = "kestrike-reconciler: core limit: the hard limit of 0 bytes stays, since this process may \
                                not raise it: where the core pattern pipes to a collector, the kernel still hands \
                                it this process's memory\n";

pub fn hard_core_limit() -> libc::rlim_t {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit`, which `getrlimit` fills.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut limit) },
        0
    );
    limit.rlim_max
}

/// When this process's hard core limit is zero, a child inherits that limit, and the text returned begins
/// after a leading [`CORE_AT_ZERO`]. A child that may raise the limit writes no such line, and `text` is
/// returned whole.
pub fn behind_core_line(text: String) -> String {
    match text.strip_prefix(CORE_AT_ZERO) {
        Some(rest) if hard_core_limit() == 0 => rest.to_owned(),
        _ => text,
    }
}
