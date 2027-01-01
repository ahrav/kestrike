# 2026-12-31. Refuse an IPv4 rule attached to a name that no link holds

A capture refuses with `rules` an IPv4 rule whose `iif` or `oif` the
tool does not mark as detached and that no link of the rule's own link
listing holds, as its name or as an alternative name (`unheld` in
`crates/kestrike/src/bind/eni.rs`, the predicate that was `unheld6`).
It does so on a host with IPv6 and on one without, whichever device the
rule was made for. Reason: the kernel resolves the name to an index when
the rule is made and matches by the index from then on. A rule made by
an alternative name of the ENI still selects the ENI once the name is
taken off. The bind detaches the rule, and no release attaches it
again, since the returned device does not carry the name. A run on
Linux 6.1.193 with iproute2 6.10.0 shows it for IPv4: with the name
taken off, the rule's printed line and its JSON object are those of the
rule with the name on its device, no link holds the name, and a route
lookup by the device still takes the rule's table. That is one kernel.

Each capture runs a fourth program,
`ip -4 -json -details -N -batch -`, fed `link show` and `rule show`
(`IP_RULES4`, `SHOWS4`), as a settled listing run with no census.
Reason: the JSON form gives the name a rule selects by as one string
and the kernel's mark of a detached name as a member. A printed line
gives the name as words, of which a name with white space is several,
and the mark as a word that a name can spell. The two arrays come from
one process, and the settled run holds a link by its index and each of
its names across the runs that agree.

Each family's rules are held to the link array
of their own process, in the accepted run of that program. The capture
compares the IPv4 program's link array with the IPv6 program's in
nothing. The count of uevents around a capture does not hold the two
together for an alternative name: in the same run the count read the
same ahead of and behind the removal of an alternative name, and moved
by one across a rename.

An IPv4 rule of that listing also refuses with
`rules` where its `iif` or `oif` is, whole, the ENI's name, an
alternative name of its address listing or a name of the link at the
ENI's index in the rules' own listing (`selects`, the predicate that
was `names6`). A listing with no link at that index refuses with `ip`.
Reason: a name the ENI gains between the address listing and the rule
listing stands in the later one alone, a link holds it, and the check
of the printed words reads the earlier names.

The IPv4 program's `rule show` stays for
the two readers of words: the lookup of a recorded gateway (`Reach`)
and the check of a line's words against the ENI's names and addresses
(`names_device`). The IPv4 rules are therefore listed twice. That cost
is accepted: the lookup model reads words, and moving it to the JSON
form is a rewrite for one process a run. The two listings are two
processes at two instants. No judgment of what a bind admits rests on
their agreement, and each such judgment reads one of them. A rule that
arrives between them is, to each judgment, a rule that came ahead of its
listing or behind it. The class of rules that the operator reads does
compare the two: a rule of the JSON listing that a listed printed line
shows stands in the class as that line alone (`shows`).

The cost: a host that holds such a rule for any device binds no ENI
until the rule is removed or a device carries the name again; the
capture cannot tell whose device the name was, and a name on another
device than the one the rule was made for passes the capture while the
rule stays attached to the first (the limits below). The operator reads
`rules` and finds the rule in the class of rules. The owner of the
host's network configuration gives the name back to the device the rule
was made for, or removes the rule and, where the host still needs it,
makes it again by a name that device holds. Where the rule was made for
the ENI to be bound, the
removal alone lets its bind pass: a rule by a name that the ENI holds
names the ENI and refuses its bind as well. Under the runbook of a
bind the operator on call
removes no rule and escalates. Of two IPv4 rules at one priority
that print the same source, destination, `iif` and `oif`, the class
can show one alone, and the next bind then shows the other. The match
of a rule to a line is one of words, so a line whose name holds white
space shows a rule by a shorter name too: beside a listed line with
`iif up ens6`, a rule at that priority and source whose `iif` is `up`
is left out of the class, which still reads whole. A capture whose read
settles starts one `ip` process more a run, and so two at the least,
beside the three processes a run of the printed IPv4 listings; a
capture that refuses ahead of its feed, as for a device under a master,
has started one. Four further
costs come with listing every link on every host:

- A bind whose check refuses ahead of its feed awaits three killed
  programs for up to the cleanup bound each, where it awaited two.
- On a host without IPv6, a device whose name or alias holds a control
  byte that `ip` prints raw refuses each bind with `ip`, as it did on a
  host with IPv6.
- On a host without IPv6, a link or a name of a link that leaves the
  host between two runs of the program refuses that bind with `ip`, as
  it did on a host with IPv6: a settled listing run takes two runs
  only where they hold each link and each name that a run before them
  printed. A bind made again reads the host without it.
- A host whose links and IPv4 rules print more than the megabyte of one
  tool's run refuses each bind with `ip`.

The rule's limits: a rule whose name another device holds by now is
admitted, also where the kernel still has it attached to the ENI, since
no listing shows the index a rule is attached to. In the run above,
with the name on a second device, a lookup by the first device still
took the rule's table and a lookup by the second did not. A selector
with the kernel's mark passes this attachment check, and no more than
that: the rule's other selector is judged by its own name and mark, and
a marked name that is a name of the ENI refuses as every rule that
names the ENI does. In the same run a renamed device that
took the name back as an alternative name got no rule back: the listing
kept the mark, and a lookup by the device missed the rule's table.

The record `eni-unrepresented-state-refuses` of
`verification/obligations.json` states the rule for both families, with
the row
`contract-change-eni-unrepresented-state-refuses-an-ipv4-rule-by-a-lost-name`
of the intake register.

In the entry of 2026-12-30 of [Decisions](../DECISIONS.md) that opens
"On a host with IPv6 a capture holds the ENI's IPv6 routes against the
kernel's own table", this replaces the words from "The rule holds IPv6
rules alone:" to "whether a bind refuses such a rule is a decision of
its own that this entry does not take." It also replaces that entry's
name `unheld6` for the second rule, and its words "names no device of
the accepted link listing": the rule holds both families, each against
the link listing of its own process.
