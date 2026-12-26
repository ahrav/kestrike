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
//! place. The name holds no generation: one joins it with the first change
//! of the ABI under which a program linked against the earlier library
//! cannot run, and the `load` target's case, which reads the name back,
//! moves with the link word.
//!
//! The script reads no file, so it names itself as its one input: a change
//! of the header, of a test or of a probe reruns nothing here.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-cdylib-link-arg=-Wl,-z,nodelete");
    println!("cargo::rustc-cdylib-link-arg=-Wl,-soname,libkestrike_c.so");
}
