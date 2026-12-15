//! The cases of a plant run's library: its checks before any worktree, the judgment of a swept plant,
//! the readers of a command's output, and the entries and the score. A case of the checks builds a
//! [`repository::Repository`] and calls `kestrike_tools::plants::prepare` with the fixture's environment
//! and directory as values; a judgment case takes its plant from such a fixture and calls
//! `kestrike_tools::plants::judge` with the row's files and outputs. A case of a run builds a
//! [`fixture::Fixture`] and starts the tool as a child process, beside stand-ins of `campaign` and of
//! the `cargo` and test executable of each proof rerun, which are this test executable started again in
//! a role ([`standins`]); a case that installs
//! the signal handlers or adopts orphaned processes starts this test executable again for itself. A
//! case of the lane's judge starts `plant-runner judge` on what such a run left ([`judged`]). A case
//! of the targets' roots starts `plant-runner roots` on a tree of its own, and through it the host's
//! `cargo` ([`roots`]). Each
//! case preserves the test process's
//! directory, environment, umask, and signal dispositions. The fixture runs Git commands as child
//! processes.
//!
//! A `git` stand-in whose case wants the tool signalled pauses, and the case sends the signal to the
//! tool, a child it holds unreaped. A stand-in that sends a signal itself does so through the fixture's
//! guard alone, which reads the stand-in's parent and process group and then sends by number: two
//! steps. The guard sends only where the process the case names is that parent and leads that group,
//! and the system gives a group's id to no new process while the stand-in lives in it, so at the send
//! the number names that process or none. The case of the spawn window also waits for the process its
//! stand-in signals only once the stand-in has marked its send.
//!
//! An expected reason holds the text a refusal composes from its words and values. Where the reason
//! carries the text of another reader (the JSON reader's errors, an operating system error), it is that
//! reader's text in this crate.
#![cfg(target_os = "linux")]

mod checkout;
mod confirmed;
mod exits;
mod fixture;
mod git_call;
mod inputs;
mod judged;
mod judgment;
mod judgment_rows;
mod options;
mod outputs;
mod planted;
mod plants;
mod proofs;
pub(crate) mod repository;
pub(crate) mod roots;
mod scores;
mod seeded;
mod signals;
mod standins;
mod store;
mod stored;
mod swept;
