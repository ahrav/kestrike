A case of `scripts/test-fis-controller.py` that calls the controller's
`episode()` on a module it loaded makes the call under
`runner_keeps_its_signals`, the means by which `in_this_process` gives the
runner its signals back: the module's `signal` is a `SignalsNoted`, the
runner's `SIGTERM` and `SIGINT` handlers and its signal mask stand behind
the call as ahead of it, and a signal the controller took is raised again
for the runner. `setUp` registers no cleanup for the handlers or the mask.
A case that sends the process a signal inside such a call holds a handler
of its own for it and unblocks it, since the signal reaches the runner
behind the call. One case finds every case of the class that holds such a
call by the call itself, runs each under handlers of its own with both
signals blocked, and reads both behind it, so a call to come outside the
means reads red. Reason: `episode()` ends with both signals at their
default action and unblocked, and nine calls in six cases left the runner
so, with `SIGINT` at the default action from the first of them on, where a
`SIGINT` ends the runner with no `KeyboardInterrupt` and no cleanup.
Cleanups in `setUp` would give the handlers and the mask back behind each
of the class's cases, of which six hold such a call; they would not pass on
a signal the controller took inside one, and they would give the state back
behind a call to come that is made outside the means, so that the case
which reads the state would read nothing of it.
