The relay of a case's containment channel in `scripts/hardware-lane.py`
(`Lane.bridge`) starts no ask of the controller once `contain_or_hold` has
begun for the case: a request it reads from then on is recorded in the
case's `channel` with the answer `not relayed: the lane had begun to close
the case`. The relay's read of that beginning and the start of its
controller are one step under a lock (`Lane.ask`, `self.admitting`), which
`contain_or_hold` takes to begin, so a close that begins behind the read
waits for the start and no controller of the relay starts inside a close.
The comment over `CLOSE_SECONDS` and the script's header no
longer state the condition on the relay's request. This entry corrects the
entry of 2026-12-07 19:50
(`docs/decisions/2026-12-07-1950-the-60-s-of-a-hardware-lane-s-close-rest-on-bounded-waits-and-the-wait-for-a-killed-controller-is-one.md`),
which had the 60 s hold under two conditions, the second being that a
request on a case's containment channel reached its relay within 20 s of
the grace's end: the 60 s now hold under the first alone, the default
`--controller-seconds`. `CLOSE_SECONDS`, `role_seconds`, the pin of the
hardware job's kill-after in `scripts/test-rust-lane.py` and
`close_seconds` of `scripts/fis-controller.py` stand as they were. Reason:
the lane joins the relay behind the close, and the relay's one ask takes
the controller's window and `REAP_SECONDS`, 40 s, from whatever moment the
request arrives, so a request that arrived late in a close of 60 s had the
join stand up to 40 s past what `role_seconds` charges, and a bound's
holder that kills the supervisor there leaves the case group's custody
unknown. From the start of `contain_or_hold` the lane stops the case's
group and asks the controller itself, so a relayed request serves nothing
there, and an ask the relay started earlier ends within 40 s of that
start, inside the 60 s. A case that ends another way, by its own exit, its
kill point, a dump's wait or a lane error, ends within its grace and
`STOP_SECONDS`, so an ask the relay started ahead of that end is over
inside the grace and the 60 s that `role_seconds` charges. Charging the
join instead would add 40 s a case to a sweep's budget for a request the
lane has no use for.
