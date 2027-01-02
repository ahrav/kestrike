//! The `tools` test executable's place for the checked scratch helper. The module `helper` includes
//! the text of `scratch.rs`, which the library's unit tests include from `src/paths_tests.rs` and
//! re-export there, and the re-export below gives it the same path here: a case of either build
//! names the type `crate::paths::tests::Scratch`, and a file that both builds compile names it by
//! that one path. The module `refusal` holds this build's helper to its refusal of an exposed
//! parent and holds the placement of `helper` by the text of the files, and the module `count`
//! holds the private types of that name to its list. The module `mount` holds the helper to its
//! refusal of a tree that holds a mount point, in a mount namespace of each case's own. All three
//! stand beside `helper` and not in it, so they have the entries that check a lineage and not the
//! one that checks none.

mod count;
mod helper;
mod mount;
mod refusal;

pub(crate) use helper::tests;
