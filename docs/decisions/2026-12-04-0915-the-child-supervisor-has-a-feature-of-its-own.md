`kept-threads` has two test features: `child`, the
supervisor of a case that runs alone in a child process, and
`test-support`, which holds `child` and adds the count of detached
threads and the hold of a thread start. `kestrike` takes `child`
alone. Reason: the count and the hold define `pthread_detach` and
`pthread_create` for the executable that links them, and the one feature
of `docs/decisions/2026-12-04-0545-one-crate-keeps-the-thread-handles.md`
put both into every test target of `kestrike`.
Miri refuses a program that defines a symbol it has a shim for: the
command of the `miri` and `sweep` lanes stopped at the first thread
libtest started, with `found pthread_create symbol definition that
clashes with a built-in shim`. On Linux a sanitizer runtime's
interceptors are weak aliases, so the two definitions stand ahead of
them and the runtime registers no thread that starts through them; the
`asan` lane, the fuzz step's worker build and the TSan step build these
targets. That part is read from the runtimes and was not run. Those
lanes select `kestrike` alone, so no other member's `test-support`
reaches their builds. The other option was `cfg(not(miri))` on the two
definitions; it clears Miri and leaves the sanitizer lanes as they were.
The four crates that read a count or hold a start keep `test-support`.
Review of pull request #2958 raised it.
