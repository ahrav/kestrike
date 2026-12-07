//! The cases of the tool `python-rise`.
//!
//! [`rule`] gives the fault of one change as data. Each case of [`range`], [`forms`] and
//! [`command`] builds a Git repository of its own under the scratch root, with the commits it
//! writes: [`range`] and [`forms`] call the tool's read on it, and [`command`] starts the built
//! binary in it. [`history`] holds what the three share.

mod command;
mod forms;
mod history;
mod range;
mod rule;
