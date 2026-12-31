# 2026-12-25. The supervisor's shell hands each of its lines to its error stream whole, in one call, and the word `supervise` hands it a handoff in front of standard error (`native::Handoff`).

Reason: a write of the shell that blocks holds its loop from the stop flag and from its child, and the handoff takes a line whole or refuses it without a wait, one line a write.
