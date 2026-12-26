# kestrike-c

`libkestrike_c.so` is Kestrike's C interface: one shared library that holds the cache crate and the native
layer, for C and C++ programs that link it or load it through `dlopen`. Its one header is
`include/kestrike.h`. [The C interface's guide](../../docs/agents/c-interface.md) states the calls and what a
caller relies on beside the header. This page states which file the library is, which names it exports and
what a load does to the process that loads it.

## The library's path

`cargo build --locked --release -p kestrike-c`, run in the checkout on a host that holds the native install,
writes `target/release/libkestrike_c.so`. The library that ships is the one this command builds. The crate's
tests build it by the same command into a directory of their own and read no other file.

The file's name carries no hash, so every release build that selects this crate writes to that path, and the
file there is the one the last such build left. A build of the whole workspace with every target,
`cargo build --locked --release --workspace --all-targets`, unifies the features of the members' development
dependencies into the library and leaves other bytes at the path, with no line that tells the two apart. The
command for this crate alone, run last, writes the shipped file back.

## The exported names

The library defines the calls the header declares as its dynamic symbols, and no other name. The list stands
once, as `EXPORTS` of `tests/abi.rs`: a case there reads `nm -D --defined-only` of the shipped library and
holds it to the list in both directions, and another holds each listed name to a call of the header.
`nm -D --defined-only target/release/libkestrike_c.so` prints the names of the file at hand.

The workspace-wide build of every target links two more definitions into the library, the `pthread_create`
and `pthread_detach` that the feature `test-support` of `kept-threads` defines for test executables. Both
names are hidden, so that library exports the same list.

## What a load does to the process

A load runs the native layer's constructors in the loading process: at program start for a program linked
against the library, and inside `dlopen` otherwise. The constructors register the native layer's drivers in
its own tables. They start no thread, leave no descriptor open, write nothing on either stream and set no
signal's action: a load leaves the action of every signal as it found it. The cases of `tests/load.rs` hold
the last of these for a program of either kind.

The library is linked with `-z nodelete`. `dlclose` returns 0 and unloads nothing, and a later `dlopen`
returns the same handle.

## The bus error

The native layer takes one signal, `SIGBUS`, and takes it late: when the process constructs its first NVMe
controller, inside a start that attaches its device, the controller registers the native layer's first error
handler. That registration saves the action the process then has for `SIGBUS` and sets the native layer's
handler in its place, once for the process. A process that constructs no controller never holds the native
handler.

From then on the native layer handles the bus faults that its registered handlers claim, and no other:

- A fault inside a thread's access to a controller's registers, as a removed device raises, is claimed. The
  handler maps memory over the registers and returns, and the access is tried again and completes.
- Every other `SIGBUS` is the program's. The handler sets `SIGBUS` back to the saved action and returns. An
  instruction that still faults then faults under that action: the process ends by `SIGBUS`, status 135 under
  a shell, or the program's own handler runs, as it would without the library.

Two limits follow from that road:

- The restore is for the whole process. Behind the first `SIGBUS` that no handler claimed, the native layer
  no longer holds the signal, so a later fault at a controller's registers goes to the program's action too.
- A delivery that does not recur is not delivered again. `raise(SIGBUS)` and a `SIGBUS` from another process
  reach the native handler while it stands, which restores the saved action and returns: the program's
  action does not run for that delivery, and `raise` returns 0. The next `SIGBUS` takes the program's action.

A program that sets a `SIGBUS` action of its own behind the first controller's construction replaces the
native handler, and then takes a removed device's faults itself.

The cases of `crates/spdk-sys/src/bus_fault_tests.rs` hold the handler's two roads with a registered handler
of their own, and the cases of `tests/load.rs` hold that a program with the library loaded and no controller
ends by `SIGBUS` on its own bus fault and keeps a handler it set ahead of the load.

All of this holds for a library built against a native install that holds every patch of
`crates/spdk-sys/native/patches/`. The build does not tell an older install apart: a library built against
an install made before `0005-env-dpdk-set-sigbus-at-first-error-handler.patch` sets the native handler at
the load, keeps no action it replaces and returns from a fault that no handler repaired, which then repeats
without end. The cases named above fail against such an install.
