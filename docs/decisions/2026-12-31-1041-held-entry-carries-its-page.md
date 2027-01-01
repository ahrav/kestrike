# A held coverage entry carries the page of its key

On 31 December 2026 we chose how the start of a coverage page write
learns the page of the entries it carries. A held entry carries its page
from its hold on. `Placed` of `crates/kestrike/src/storage/cache/coverage.rs`
is an entry with the page of its key and the page count that page was
asked under, and its one constructor asks `page_of`. `Carried` holds the
entries of one page write and takes placed entries of one page and one
count alone. `Fencing::cover_begin_carried` writes them under the page
they carry: it places none of them again, and no hull of one.
`Fencing::cover_begin` and `Fencing::hold` keep their signatures: each
places its entries and runs the same body as the owner's path, so one
mechanism stands under both entry points.

Reason: since the whole key chooses a key's page, the page is a keyed
hash. The owner's write path asked it for every entry a page write
carries and twice for every hold. The safety rule is that a write commits
an entry under the page of its key for the shard's page count. A page
that only a hashing constructor can make keeps that rule without a
second hash, and three assertions of every build compare the words the
entries carry: one page and one page count for a write, and the shard's
own page count at the write and at the hold.

What this gives is a rule on placement, and no count of every ask of
`page_of`. A new hold places its entry once. Nothing places that entry
again to route it: into the coverage, into the held list, into its page
write, or for a hull that the write's merge makes. Four other uses still
ask a key's page behind that placement, in two kinds.

Two ask it to read whether the key's page is saturated, and only while
some page of the shard is:

- A lookup of the coverage (`Coverage::covers`, `Coverage::excludes`).
  The hold's own lookup of its entry is one, so a hold then asks its
  key's page a second time, also where the key lies on a page that is
  not saturated.
- The upkeep of the coverage's table. An insertion that grows the table
  or drains the table it replaced asks the page of each entry it moves
  (`Coverage::advance`) and drops the entries of a saturated page. It
  routes no entry of the hold or the write that caused it.

Two ask it whatever the pages hold:

- The removal's question whether to spare what stands above the
  invalidated interval, a resident or a fill in progress
  (`Fencing::spares`, `Coverage::admits_with`). A hold of versions 3 to
  5 beside an upload of version 7 asks its key's page a second time.
- The probe for a repeat (`Fencing::acknowledged_blocks`). A wire
  INVALIDATE takes it where the coverage holds the low end of its
  interval and no held pair names its entry, whether it then ends as a
  repeat or takes a new hold.

So one ask a hold is the count of a fresh local key with nothing to
spare and nothing to probe, over pages that are not saturated, as the
case of the owner's count arranges it. It is no bound on a hold in
general.

What we set aside, and why:

- A call that takes the page beside its entries. The callee could only
  trust that page or hash each key again. The first gives up the refusal
  of an entry under another page than its key's, and the second saves
  nothing.
- A body over a slice of placed entries. The merge and the key index
  read a slice of plain entries, so the body would copy the entries once
  more or three functions of the merge would become generic. `Carried`
  keeps the one copy the held list already made.
- A page count kept once for the owner's held list. A stored page is a
  page of one count, so the count stays with the page, and an entry that
  reached a fencing of another count is refused where it would be
  written. No path of this tree carries one there: a shard's page count
  is fixed when its record is created.
- A `Placed` packed to four bytes, which keeps the size of a row in the
  owner's held list. The hold then copies the value in pieces that the
  processor cannot forward from the stores before them, and the hold read
  slower than it did with two asks. `Placed` keeps its natural layout,
  and a row of the held list grows by eight bytes, 32,768 bytes over the
  4,096 rows of one owner; `docs/sizing.md` states the start charges
  that follow.
- A placed entry handed on by value. The hold's callees then read a
  copy that their caller had just stored in narrower words, the key as
  32-bit words and the page as two 16-bit words, and such a load waits
  for its stores. The hold hands the entry on by reference, and each
  callee reads it where the hold stored it.
- The four other asks that stand above: the two under a saturated page,
  the removal's question and the probe for a repeat. Each stands on a
  path of its own and would need the page handed through further calls.
  They stay as they are.

`Coverage::add`, which asks a key's page, is compiled for the test build
alone, since the hold and the write no longer call it.

What carries a placed entry, and what it cannot cross. The page and the
page count of a placed entry are memory of one owner: its held list and
the entries of a write it starts. They are written to no store and no
checkpoint, and a page holds plain entries.

- Within one owner the hold places its entry under the page count of the
  fencing the owner installed (`Fencing::pages`), and the held list hands
  it to that fencing at the page write. An owner installs one fencing
  and never another (`Owner::install_coverage`), and a fencing takes its
  page count once, from the shard record it is made for (`Fencing::new`).
  The two counts that the write and the hold compare are that one word.
- The step to page format 2 changes the function that places a key and
  not the count of pages it places it among. `Placed::new` asks the
  function of format 2, by which a tenure places every key. A tenure
  takes a read page of format 1 only where the page means the same under
  both formats (`keeps_meaning`) and withdraws on any other, and an owner
  installs a fencing only once every page is fenced. So no entry is
  placed under format 1, and nothing placed is converted: what crosses
  the conversion is the plain entries of a page, which the tenure that
  reads them checks against the page of each key (`entries_on`).
- A restore of the store's table brings back no placed entry and changes
  none, since none is stored, and this account ends at that boundary of
  memory. A process that runs across the restore keeps its fencing and
  its held entries, and a fencing reads no page count from the store
  behind `Fencing::new`. A new owner, behind a restore as behind a
  restart or a takeover, starts with no held entry. Where its start
  admits the shard record and its fencing succeeds, it takes the page
  count and the coverage of the records it accepted. What those records
  hold behind a restore is no effect of the fencing: a client that opens
  a table restored under a new identity refuses the shard record by its
  namespace, a table that went back can lack an exclusion that a later
  tenure committed, and complete coverage at a reopening is the premise
  RESTORE of `docs/storage-assumptions.md`, which
  `docs/runbooks/failover/RB-store-degraded.md` keeps under "Store
  restore".

This replaces no earlier decision.
