//! The cases of the tool `python-rise`.
//!
//! [`rule`] gives the fault of one change as data. Each case of [`range`], [`forms`], [`frozen`]
//! and [`command`] builds a Git repository of its own under the scratch root, with the commits
//! it writes: [`range`], [`forms`] and [`frozen`] call the tool's read on it, and [`command`]
//! and one case of [`frozen`] start the built
//! binary in it. [`replies`] puts a stand-in in the place of `git` for one command of the read.
//! [`history`] holds what they share.

mod command;
mod exceptions;
mod forms;
mod frozen;
mod history;
mod range;
mod replies;
mod rule;
mod script;
