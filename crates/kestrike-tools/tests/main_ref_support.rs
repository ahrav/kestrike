//! The ref names that the default-base cases of `red-green` and `mutants-diff` put into a fixture
//! repository.
#![cfg(target_os = "linux")]

/// The remote-tracking ref whose commit the default base is the head's merge base with.
pub const MAIN: &str = "refs/remotes/origin/main";

/// Refs of a clone without [`MAIN`], in this order: two that answer the short name `origin/main`,
/// five that answer Git's revision lookup of the full name, and one below the full name.
pub const LOOKALIKES: [&str; 8] = [
    "refs/heads/origin/main",
    "refs/tags/origin/main",
    "refs/heads/refs/remotes/origin/main",
    "refs/tags/refs/remotes/origin/main",
    "refs/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main/HEAD",
    "refs/remotes/origin/main/child",
];

/// The branch and the tag that carry the full name of [`MAIN`].
pub const CARRIERS: [&str; 2] = [LOOKALIKES[2], LOOKALIKES[3]];

/// `other_width` returns a full object ID of the other Git hash width: 64 digits for an ID of 40, and
/// 40 digits otherwise. Git reads an ID of the other width as a name.
pub fn other_width(id: &str) -> String {
    "a".repeat(if id.len() == 40 { 64 } else { 40 })
}
