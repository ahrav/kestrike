# 2027-01-02. Six states of a fill get a second form, whose hold waits for a publication and whose check fails an acknowledged put that is gone

The decision. The gated exercise of a held write gains one word,
`KESTRIKE_CELL_BEHIND`, whose one value is `publication`. Beside one of the
six states of a fill (`segment-write`, `segment-landed`, `header-write`,
`header-landed`, `suffix-write`, `suffix-landed`) under the event arm, the
cycle's first tenure holds the first write that the state names behind the
first publication, and not the first such write of the tenure
(`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/`).

- **The word.** One reader (`instant::behind`) reads it for the gated
  `start`, its owner, the crash exercise's `fill` and the gated `check`. An
  unset and an empty word are the form that stood. Another word, the word
  beside `activation-write`, `root-slot-write` or `root-slot-landed`, beside
  no state, beside a point, beside a takeover's form and under `control`
  exit 2 ahead of every record and every act of the command.
- **The hold.** It is the hold of a crash exercise's point
  (`Writes::behind`, `Hold::takes`): every write ahead of the first
  publication passes on. The owner says `HOLDS` as for every state's hold.
- **The record.** The `armed` line of `cell-writes` states `behind` as a
  point's line does, and a fifth member, `"by":"instant"`. A state's line and
  a point's stay byte for byte. The three forms are told apart by that line
  alone (`hold::formed`), and a later `start`, an owner, a `fill` and a
  `check` whose words name another form than the line states do not take the
  cycle: exit 2, or `check:reading` at the check. The replay holds both
  waiting forms to one rule (`hold::publications`). No form number moves: a
  reader of the tree ahead of this decision takes a line of five members as
  no line of the record.
- **The fill.** Behind the look at the confirmed trip record, the `fill`
  prints `HELD` and then, in one write, `ACKED` with the count of the fills
  that the owner acknowledged to it and of the keys whose last acknowledged
  act is a fill, and `INSTANT`. It counts an act only once its sender began
  the next request, which stands behind the act's synced ledger row. Told of
  no such key, it prints no line and exits 1.
- **The check.** Behind the cell's own failure and the facts of the reading,
  the check reads `check:reading` where the ledger holds a row that neither
  the tenure ahead of the cut nor this run wrote and where no key is an
  acknowledged put, and `check:missed-fill` where the check report it is
  tied to counts a missed fill. The count is the cell's own `missed_fills`.
  One line `READBACK` states the count of acknowledged puts, the count of
  missed ones, the first that is gone, and the first act of the pattern with
  no row, which is named and fails nothing.

The invariant: a put that a client was told is stored ahead of the cut
reads back whole behind the next start, or the cycle fails and names the
put; no hold, no line and no check lets such a put go in silence.

Reason. Each of the nine states holds the first write of the tenure that it
names. At the six states of a fill the cut so comes under the first fill,
and as a rule no put was acknowledged ahead of it. The check read each
completed write back from the device, and a put that was acknowledged and
missed failed nothing. A passing cycle showed nothing of the one promise
that a client has.

The second form stands beside the first and does not replace it. The first
fill of a tenure is a state of its own: its writes meet a store that holds
no fill, which no cycle behind a publication meets, and the nine states keep
their hold, their records, their prints and their check with no word.

Its limit: one hold a tenure, so one cycle shows one state, at one place of
one fill. An act that was under way at the cut is named and judged by
nothing. Where that act invalidates a key whose last row is an acknowledged
fill, a miss of that key fails the cycle: the rule can fail a cycle in which
nothing was lost, and passes none in which something was.

What the product does today stands as a case: at `suffix-write` behind a
publication the owner has acknowledged the held put ahead of the write of
its record, and the cycle over the simulated disk reads `check:missed-fill`
(`an_acknowledged_put_whose_block_was_held_is_gone_and_the_check_says_so`).
The change that puts the acknowledgment behind the write turns that case
round, in the same change.

The guide states the form under "A cut behind an acknowledged put"
(`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/guide.md`).
