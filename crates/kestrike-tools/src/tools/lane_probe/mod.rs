//! The tool `lane-probe` runs a command for a lane and holds its ending to two values the lane
//! gives: the command's exit status, and the first line of its standard error that starts with a
//! prefix.
//!
//! ```sh
//! bash scripts/tool.sh lane-probe [pair] STATUS PREFIX LINE COMMAND [ARGUMENT ...]
//! ```
//!
//! The command reads the tool's standard input, and its standard output goes to the null device.
//! The tool reads the command's standard error from a pipe and writes each byte to its own
//! standard error as it arrives, so its verdict rests on the bytes the command wrote and on no
//! file that a name reaches. It exits 0 where the command exited with `STATUS` and the first line
//! of its standard error that starts with `PREFIX` is `LINE`, whole and by its bytes; an empty
//! `PREFIX` takes the first line. With the word `pair` ahead of `STATUS`, `LINE` is that line's
//! opening, by its bytes, and behind it the line holds, to its end, a pair of digests:
//! `{"install":H,"commit":H}` with no space, each `H` 64 lowercase hexadecimal digits in double
//! quotes, or `null` in the first one's place. The tool holds the pair to that form and to no
//! digest's value. Every other ending exits 1 with one line behind the command's
//! own, which names each fault, or 120 where that line cannot be written; words the tool cannot
//! read exit 2 with the usage, or 120 where the usage cannot be written. The tool's ending sets the
//! catching of SIGXFSZ ahead of the read of its words; where that fails, the tool starts no command
//! and writes one line that names the cause and is not the usage, with the signal neither caught
//! nor blocked: it exits 2 behind that line and 120 where the line's write fails, and the signal
//! ends it where that write passes a file size limit under the signal's default action. Where its
//! copy of the command's standard error ends inside a
//! line, it writes one line feed ahead of its own line, so that line holds no byte of the
//! command's; a run that passes writes no byte of the tool's. The tool sets no limit: the caller
//! runs it under one. The tool reads the command's standard error until its last writer has closed
//! it, or a read fails, and then waits for the command's exit, so a process that holds that stream
//! open behind the command's exit holds the tool for as long, as does a command that closes the
//! stream and runs on, and the caller's limit is the bound where neither ends.
//!
//! `first.rs` reads the line, and `command.rs` starts the command and states the verdict.

pub const NAME: &str = "lane-probe";

mod command;
mod first;

pub use command::{USAGE, run};
