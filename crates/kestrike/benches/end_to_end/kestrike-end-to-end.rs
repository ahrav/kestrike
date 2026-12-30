//! ```text
//! kestrike-end-to-end measure SETTINGS [OWNER_INSTALL OWNER_COMMIT]
//! kestrike-end-to-end load SETTINGS [OWNER_INSTALL OWNER_COMMIT]
//! kestrike-end-to-end --version | -V
//! ```
//!
//! The end-to-end benchmark's program: the measuring driver, run over a hosted client. This
//! root holds its entry alone and stands with the program's files under `benches/end_to_end/`,
//! where one bin table of the crate's manifest names it; the module beside it states the words,
//! the run and its exit status.

#[path = "mod.rs"]
mod end_to_end;

fn main() -> std::process::ExitCode {
    end_to_end::main()
}
