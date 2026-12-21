//! Links the crate's shared library with `-z nodelete`, so the loader keeps
//! it mapped until its process exits: a `dlclose` of the last handle unloads
//! nothing, and the native layer's registries and the threads it started
//! outlive every handle.
//!
//! Names the library's file name as its soname. A program that gives its
//! linker the library's file, in place of `-lkestrike_c`, then records that
//! name as the library it needs, and the loader finds the library on the
//! program's search path wherever the file stands. Without a soname the
//! linker records the path it was given, and the program loads from no other
//! place.

fn main() {
    println!("cargo::rustc-cdylib-link-arg=-Wl,-z,nodelete");
    println!("cargo::rustc-cdylib-link-arg=-Wl,-soname,libkestrike_c.so");
}
