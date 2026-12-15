//! The unit test files of the tool `measure-drive`, with the tool's items they name. The tool's
//! root declares this one module, so a case joins or leaves the directory here.

use super::{Admission, Client, Decided, Plan, StandIn, Stop, Tape, command, drive, samples};

mod command_tests;
mod readers_tests;
mod samples_tests;
mod seal_tests;
mod span_tests;
mod support_tests;
