# kestrike-c

`libkestrike_c.so` is Kestrike's C interface: one shared library that holds the cache crate and the native
layer. [The C interface's guide](../../docs/agents/c-interface.md) states the header, the calls and what a
caller relies on. This page states which file the library is, where its exported names are listed and what a
load does to the signals of the process that loads it.

## The library's path

`cargo build --locked --release -p kestrike-c` writes `target/release/libkestrike_c.so`, and the library that
ships is the one this command builds. The crate's tests build it by the same command into a directory of
their own and read no other file.

The file's name carries no hash, so every release build that selects this crate writes to that path, and the
file there is the one the last such build left. A build of the whole workspace with every target,
`cargo build --locked --release --workspace --all-targets`, unifies the features of the members' development
dependencies into the library and leaves other bytes at the path, with no line that tells the two apart. The
command for this crate alone, run behind it, writes the shipped build to the path again.

## The exported names

The library defines the calls the header declares as its dynamic symbols, and no other name. The list stands
once, as `EXPORTS` of `tests/abi.rs`, and the guide says which cases hold it.
`nm -D --defined-only target/release/libkestrike_c.so` prints the names of the file at hand.

The workspace-wide build of every target links two more definitions into the library, the `pthread_create`
and `pthread_detach` that the feature `test-support` of `kept-threads` defines for test executables. Both
names are hidden, so that library exports the same list.

## What a load does to the process

A load runs the native layer's constructors in the loading process: at program start for a program linked
against the library, and inside `dlopen` otherwise. The constructors register the native layer's drivers in
its own tables. They start no thread, leave no descriptor open, write nothing on either stream and give no
signal a handler. The cases of `tests/load.rs` hold the last of these for a program of either kind: behind
the load the program's own bus fault ends it by `SIGBUS`, status 135 under a shell, and a `SIGBUS` handler it
set ahead of the load still runs.

## The bus error

The native layer's environment library holds a `SIGBUS` handler for the faults of a removed NVMe device. It
sets that handler when the process constructs its first NVMe controller, which registers the layer's first
error handler: the registration saves the action the process then has for `SIGBUS` and sets the native
handler in its place, once for the process. No call of this library constructs a controller, since a start
through the C interface is a client's and refuses an inventory that records a storage controller. So a
process that holds the library through its interface alone never holds the native handler. The cache's own
programs that attach a storage device do.

Where the native handler stands, the native layer handles the bus faults that its registered handlers claim,
and no other:

- A fault inside a thread's access to a controller's registers, as a removed device raises, is claimed. The
  handler maps memory over the registers and returns, and the access is tried again and completes.
- Every other `SIGBUS` is the program's. The handler sets `SIGBUS` back to the saved action and returns. An
  instruction that still faults then faults under that action: the process ends by `SIGBUS`, or the
  program's own handler runs, as it would without the library.

Two limits follow from that road:

- The restore is for the whole process. Behind the first `SIGBUS` that no handler claimed, the native layer
  no longer holds the signal, so a later fault at a controller's registers goes to the program's action too.
- A delivery that does not recur is not delivered again. `raise(SIGBUS)` and a `SIGBUS` from another process
  reach the native handler while it stands, which restores the saved action and returns: the program's
  action does not run for that delivery, and `raise` returns 0. The next `SIGBUS` takes the program's action.

The cases of `crates/spdk-sys/src/bus_fault_tests.rs` hold the two roads through a registered handler of
their own.

One more holder of the signal stands beside this one. While the native environment maps a huge page, at its
start and when its heap grows, DPDK sets a `SIGBUS` handler of its own for the time of that mapping and
then sets back the action it found.

All of this holds for a library built against a native install that holds every patch of
`crates/spdk-sys/native/patches/`. The build does not tell an older install apart: a library built against
an install made before `0005-env-dpdk-set-sigbus-at-first-error-handler.patch` sets the native handler at
the load, keeps no action it replaces and returns from a fault that no handler repaired, which then repeats
without end. The cases named above fail against such an install.
