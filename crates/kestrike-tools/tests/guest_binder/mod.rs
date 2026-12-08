//! The stand-in runs in a private directory for each row, including its backing and state files.

#![cfg(target_os = "linux")]

mod recorded;
mod setup;
mod sleeping;
mod texts;
mod tool;
