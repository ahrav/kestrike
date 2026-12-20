# kestrike-c

`libkestrike_c.so` is Kestrike's C interface: one shared library that holds the cache crate and the native
layer, for C programs that link it or load it through `dlopen`. It exports one call, which returns the
generation of the interface's ABI, 1. The crate ships no header, so a program declares the call itself:

```c
#include <stdint.h>

uint32_t kestrike_version(void);
```

## Build

`cargo build --locked --release -p kestrike-c`, run in the checkout on a host that holds the native install,
writes `target/release/libkestrike_c.so`. Two builds of one commit by that command give the same bytes.

The file's name carries no hash, so each release build that selects this crate writes to that path.
`cargo build --locked --release` for the whole workspace leaves a file of the same size and other bytes
there, and prints no line that tells the two apart. The command for this crate alone, run last, writes the
shipped file back.

## What a host needs

The library names the shared libraries it needs in its dynamic section, and the loader's error names the
first one a host lacks. `readelf -d libkestrike_c.so` lists them and `readelf -V` the symbol versions. A
build on Amazon Linux 2023 for AArch64 needs `libuuid.so.1`, `libssl.so.3`, `libcrypto.so.3`, `libnuma.so.1`,
`libm.so.6`, `libgcc_s.so.1` and `libc.so.6` with symbol versions up to `GLIBC_2.34`.

The library is compiled for the build host's CPU, as the native install is. On a CPU that lacks an
instruction of the build host's, a load ends the loading process with `SIGILL` inside one of the native
layer's constructors, ahead of any line of the library.

## What a load does to the process

A load runs the native layer's constructors in the loading process, at program start for a program linked
against the library and inside `dlopen` otherwise. They start no thread, leave no descriptor open and write
nothing.

One constructor sets the process's `SIGBUS` action to the native layer's handler and keeps no record of the
action it replaces:

- A `SIGBUS` handler that the program set before the load no longer runs.
- Until the process constructs an NVMe controller, the handler returns without acting. A bus error in the
  program's own code then repeats at the faulting instruction without end, where the same program without
  the library ends with `SIGBUS`, and a `SIGBUS` that another process sends is dropped.
- A `SIGBUS` action that the program sets after the load replaces the native layer's handler.

The load gives no other signal a handler. The load case of `tests/load.rs` holds that: its probe lists the
signals with a handler, and the case expects `SIGBUS` alone.

The library is linked with `-z nodelete`. `dlclose` returns 0 and unloads nothing: a later `dlopen` returns
the same handle without running a constructor, and the `SIGBUS` action stays the native layer's.
