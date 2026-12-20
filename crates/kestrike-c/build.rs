//! Links the crate's shared library with `-z nodelete`, so the loader keeps
//! it mapped until its process exits: a `dlclose` of the last handle unloads
//! nothing, and the native layer's registries and the threads it started
//! outlive every handle.

fn main() {
    println!("cargo::rustc-cdylib-link-arg=-Wl,-z,nodelete");
}
