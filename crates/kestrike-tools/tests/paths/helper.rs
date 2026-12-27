//! The `tools` test executable's inclusion of the checked scratch helper. The module `tests` is
//! the text of `scratch.rs`, which takes `SHARED` of the library's `ownership` module from this
//! one by `super::`. This module holds no case and declares no other module, so the items the
//! text marks `pub(super)` end here: no case of the executable names `Scratch::unchecked`, the
//! entry that checks no lineage.

use kestrike_tools::ownership::SHARED;

#[path = "scratch.rs"]
pub(crate) mod tests;
