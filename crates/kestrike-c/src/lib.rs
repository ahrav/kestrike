//! Kestrike's C interface.
//!
//! The crate builds one shared library, `libkestrike_c.so`, for C programs
//! that link it or load it through `dlopen`. The library that ships is the
//! one `cargo build --locked --release -p kestrike-c` builds, an invocation
//! for this crate alone: a build of the whole workspace unifies features
//! across its members and can give another artifact.
//!
//! The library holds the cache crate and, through it, the native layer:
//! every SPDK and DPDK archive the native build links whole, with the
//! constructors that register the NVMe PCIe transport, the PCI bus, the ENA
//! PMD and the ring mempool handlers. The cache crate links the native layer
//! on 64-bit Linux alone, and the crate is built for that target alone: its
//! build script links the library with `-z nodelete`, an option of ELF
//! linkers, so that it stays mapped until its process exits. The crate's
//! test targets hold no case on another target.
//!
//! [`kestrike_version`] is the one exported call.

// rustc links a dependency's archives into a shared library only where the
// library names the dependency. This import is that name: without it the
// library still links and holds no native layer, and the load test's read
// of the constructors fails.
use kestrike as _;

/// The generation of the interface's ABI that this library implements.
const ABI_GENERATION: u32 = 1;

/// Returns the generation of the interface's ABI, 1.
///
/// In C: `uint32_t kestrike_version(void)`. The call takes nothing, reads no
/// state and cannot unwind, so a program may make it at any time and from
/// any thread.
#[unsafe(no_mangle)]
pub extern "C" fn kestrike_version() -> u32 {
    ABI_GENERATION
}
