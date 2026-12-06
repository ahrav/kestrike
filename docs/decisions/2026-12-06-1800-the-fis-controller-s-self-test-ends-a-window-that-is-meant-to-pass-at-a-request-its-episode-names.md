An episode of `scripts/test-fis-controller.py` whose subject is a window
that passes ends that window at a request its plan names, and does not wait
the window's length out. The plan's `clock_skips` names the request and its
count; at that request the fake AWS adds the window's length to the clock of
the controller, which such an episode runs under the launcher `CLOCKED`:
the launcher loads `scripts/fis-controller.py` from its file and gives its
`time` the host's clock plus the seconds the fake wrote. The host's clock
still runs under it, so the fakes' own clocks, the sleeps and the call
allowances are as in a plain run, and every call inside a window keeps the
window's whole room. Seven cases use it: the six with the ten-second
window of `WINDOW_OF_CALLS`, and the paged listing with its 11 s scan. The
paged listing's case then asserts that no request follows the one its
scan's window ended at. An episode with no `clock_skips` runs the script
itself, as before. Reason: the operator contract has one `effect_timeout_seconds`
for every window of an episode, so a window wide enough for the fake calls
that must answer inside one also made the window that is meant to pass ten
seconds long, and the file took 58 s longer alone than before those windows
were widened. With a skip a window that passes costs no wait, and the
calls keep their room.
