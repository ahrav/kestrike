//! ```text
//! kestrike-end-to-end measure SETTINGS [OWNER_INSTALL OWNER_COMMIT]
//! kestrike-end-to-end load SETTINGS [OWNER_INSTALL OWNER_COMMIT]
//! ```
//!
//! The end-to-end benchmark's program: the measuring driver, run over a hosted client. This
//! root holds its entry alone; the program's files stand under `benches/end_to_end/`, whose
//! module states the words, the run and its exit status.

#[path = "../../benches/end_to_end/mod.rs"]
mod end_to_end;

fn main() -> std::process::ExitCode {
    end_to_end::main()
}
