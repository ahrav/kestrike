//! The `tools` test executable's place for the checked scratch helper. The module `tests` is the
//! text of `scratch.rs`, which the library's unit tests include from `src/paths_tests.rs` and
//! re-export there, so a case of either build names the type `crate::paths::tests::Scratch`, and a
//! file that both builds compile names it by that one path. The import below supplies the two
//! library names the text takes by `super::`. The module `count` holds the private types of that
//! name to its list.

use kestrike_tools::ownership::{SHARED, shared_directories_for};

mod count;

#[path = "scratch.rs"]
pub(crate) mod tests;
