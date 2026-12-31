# 2026-12-31. A GET without a place waits through its client's first two repeats

A GET that finds none of its owner's places free now waits for one while any
GET of its client reads or still leaves the card (`ServeCore::wait` in
`crates/kestrike/src/net/serve.rs`). The client's first two repeats join the
wait: the GET keeps its place in the line and its deadline. The third, 21 ms
behind the send, ends the wait with `RequestPressure`. The wire slots of the
client's session bound how many of its GETs wait. Before this change a client
had at most as many waiting GETs as it had GETs that read or drained, one past
that count was refused at once, and the first repeat ended each wait.

Reason: clients send in bunches, and a bunch comes from one client while
another one may hold the common places. Then few of the first client's GETs
read, so few could wait, and the owner refused the others although its places
came free many times inside a repeat interval. On an EBS volume inside its rate
the count of the waiting GETs missed the bound on refused GETs. A wait with no
count that ended at the first repeat missed it on a simulated volume that
stands still for a few milliseconds at a time: every place is then held for
longer than 3 ms, and each GET that waited was refused a moment before a place
came free. A wait through two repeats kept the bound on both.

A place that comes free goes to a waiting GET of the client that holds the
fewest places, among the clients that it is open to, and then to the nearest
deadline (`ServeCore::next_waiting`). The counts alone pick those clients, so a
freed place loads no waiting GET of the others. It went first to the client
whose GET ended. While that client's waiting GETs were bounded by its reads,
its line ran empty now and then and a common place moved to another client.
With no such count a client that sends bunches would have kept every common
place that it once took.

What it costs: where clients ask for more than a volume gives, the line stands
full and each wait goes to its end. A served GET then comes up to 21 ms later,
and a refusal is told 21 ms behind the send in place of at once. A service that
goes to its origin at the refusal goes there that much later. The time is
bounded by the client's own repeats and by no reading of the owner's. A GET
whose client sends nothing more waits until its own deadline.

What was tried and left. Fourteen bounds on the waiting GETs by the time that
the owner's last hits held their places: each missed the bound on the volume or
refused late on a slow one, since a mean over the last hits says little of the
next bunch. Two GETs for each read command of an EBS plan missed it as well,
and each further GET a command makes the others wait longer behind a client
that keeps every place of its session. A place for the client whose GET ended
first missed it for a client that asks for few GETs beside one that sends
bunches. A wait through one repeat, 9 ms, lost GETs behind a simulated stand of
10 ms.

A limit of 12 ms was tried beside this form: a fresh GET is refused at once
while GETs of its client wait and the last of them that left the line for a
place had stood in it for longer. Above the rate it halves a served hit's time
and tells each refusal at once. On a simulated disk it lost more GETs than this
form at each load where either lost one, since one read alone can take 12 ms
there. It can follow as a change of its own with a limit drawn from the
device's service time.

What stays open: `hdd`. Its owner holds 8 GETs, and a read of it takes some
four times as long as one on `ebs`, so a line behind the 8 places outlasts 21
ms below the full rate as well. This form refuses fewer GETs there than the one
before it at each load read, and keeps to one in 10,000 up to 0.65 of what the
8 places carry with at most five clients. The sizing page gives that load, and
the case
`an_owner_refuses_one_get_in_10_000_at_most_up_to_the_load_to_plan_for` holds
it. A longer wait for that kind, or another count of places, would be a change
of its own.

The readings stand in the campaign's private record, sha256 869b51658c74bfcdb0401bd89b82f7d45d1da8856de920fd86802ea9257e7d53.

What stays: a GET of a client whose GETs all wait behind a fill is refused at
once, since no end of a read of its own frees a place for it. A place of a
client's own is open to that client alone. A waiting GET past its deadline is
passed over.
