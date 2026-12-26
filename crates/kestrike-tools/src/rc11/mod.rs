//! The rc11 judge credits a litmus test's herd7 result only where it matches the test's entry in the
//! declaration of its [`Set`].
//!
//! [`relation`] checks the declaration's bases and variants before [`judgment`] reads any herd7
//! output, and [`report`] turns a judgment into a report and a receipt. A test that declares `base`
//! true is a base, declared `Never`; a test whose `drops_from` names a base is a variant, whose
//! program is the base's with one or more fence lines removed. Each fence of a base is dropped alone
//! by some variant, and each base has a `Sometimes` variant, whose result witnesses that the condition
//! is reachable in that variant.

pub mod command;
pub mod identity;
pub mod judgment;
pub mod reader;
pub mod reads;
pub mod relation;
pub mod report;

use reader::Form;

pub const EXPECTED: &str = "verification/rc11/expected.json";

pub const LITMUS: &str = "verification/rc11/litmus";

/// The litmus directory holds each test as `<name>.litmus`.
#[derive(Debug, PartialEq, Eq)]
pub struct Set {
    /// The word the command's `--set` takes.
    pub name: &'static str,
    /// The repository path of the declaration.
    pub expected: &'static str,
    /// The repository path of the litmus directory.
    pub litmus: &'static str,
    pub form: Form,
    /// The assumptions a receipt of the set states.
    pub assumptions: [&'static str; 2],
}

pub const RC11: Set = Set {
    name: "rc11",
    expected: EXPECTED,
    litmus: LITMUS,
    form: Form::C,
    assumptions: [
        "finite C11/RC11 litmus evidence for the inventoried encodings only",
        "the Rust translation, compiler and hardware obligations stay separate",
    ],
};

pub const AARCH64: Set = Set {
    name: "aarch64",
    expected: "verification/aarch64/expected.json",
    litmus: "verification/aarch64/litmus",
    form: Form::AArch64,
    assumptions: [
        "finite litmus evidence under herd7's aarch64.cat for the declared instruction sequences only",
        "the emitted machine code, the kernel and the processor obligations stay separate",
    ],
};

pub const SETS: [&Set; 2] = [&RC11, &AARCH64];

pub const SET_NAMES: [&str; 2] = [RC11.name, AARCH64.name];

impl Set {
    pub fn named(name: &[u8]) -> Option<&'static Set> {
        SETS.into_iter().find(|set| set.name.as_bytes() == name)
    }

    pub fn module(&self) -> Option<&'static str> {
        (*self != RC11).then_some(self.name)
    }
}

#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod test_support;
