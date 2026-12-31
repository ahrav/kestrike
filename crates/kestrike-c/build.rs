//! Links the crate's shared library with `-z nodelete`, so the loader keeps
//! it mapped until its process exits: a `dlclose` of the last handle unloads
//! nothing, and the native layer's registries and the threads it started
//! outlive every handle.
//!
//! Names the library's file name as its soname. A program that gives its
//! linker the library's file, in place of `-lkestrike_c`, then records that
//! name as the library it needs, and the loader takes the first file of that
//! name on the program's search path. Without a soname the
//! linker records the path it was given, and the program loads from no other
//! place. The name holds no generation, and a change of the ABI version
//! joins none to it: a program built against a header of another version
//! loads the library, and its start is refused at its record's head words
//! with `KESTRIKE_START_CONFIG_RECORD`. A generation joins the name with the
//! first change that the version word cannot refuse at the start, or with
//! the first step that installs the library under a name of its own for
//! programs this repository does not build; the `load` target's case, which
//! reads the name back, moves with the link word then.
//!
//! The script reads no file, so it names itself as its one input: a change
//! of the header, of a test or of a probe reruns nothing here.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-cdylib-link-arg=-Wl,-z,nodelete");
    println!("cargo::rustc-cdylib-link-arg=-Wl,-soname,libkestrike_c.so");
}
