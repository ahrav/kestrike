The child supervisor of `kept-threads` joins each of a child's two reader
threads at the child's end, once the drain of its pipe finds the reader's
sender gone, and keeps in its list only the handle of a reader whose pipe
stayed open past the drain or whose child dropped before its end. The
other option was to keep every reader's handle in the list and join it at
a later child's start, as
`docs/decisions/2026-12-04-0545-one-crate-keeps-the-thread-handles.md`
left it. Reason: the readers
of the last child a process starts then stayed finished and unjoined until
the process exited, which ThreadSanitizer's exit check reports as a thread
leak, and the TSan step runs cases of `kestrike` that start such
children. A sender that is gone means the reader's closure has returned,
so the join waits only for the thread's exit. Turning the exit check off
in the lane was not taken: it removes a check from the lane. The TSan step
was not run for this change; review of pull request #2958 raised it.
