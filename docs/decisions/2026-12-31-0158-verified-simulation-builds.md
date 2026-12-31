# Build simulations from the last verified batch

From 31 December 2026, build simulations from `verified`. A batch
on `main` may still be waiting for the full suite.
The publisher fetches the remote branch into an explicit tracking ref
and resolves that commit before it reads or stores a build. A failed
fetch leaves the current build in place. Each running publisher needs
the new binary before a batch can land on the short gate alone.
