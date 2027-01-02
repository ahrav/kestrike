# 2027-01-02. A page job takes the waiting pages on both sides of its start, and its walk ends at the next empty answer behind the last page

`Duties::cover` of `crates/kestrike/src/host/duties.rs` fills one job of page
writes by a walk over the shard's pages. The walk begins above the page the
last walk took last. Where it passes the shard's last page and the job has
room, it goes on from the first page, so one job takes the pages that wait
above its start and those below it. A walk that began at the first page is
whole in one pass. Before, a walk that had found a page, or that followed
requests kept from the job before, ended at the last page and left the pages
below its start to the next job.

**The walk ends at the next empty answer, and `next_page` takes no bound.**
Behind the last page the walk asks `Owner::cover_begin_past` from the first
page until it gives no page. Ahead of that answer `HeldPairs::next_page`
reads the pages above the start once more and takes none of them: each was
taken by this job and flies, or stands in `page_waiting`, and a page is
held, landed and thrown back only between two calls of `cover`. Reason: the
flight check of `next_page` is the tree's one rule for one write of a page
in flight. A bound on the walk's end would state that rule a second time, in
a file of `net/` and behind a changed public signature, and no case could
tell the two apart. The second reading is short: it passes over the pages of
this job, fewer than the job's request limit while the walk has room, and the
pages of `page_waiting`, fewer than `AT_ONCE` while the walk runs.

**`page_after` is set by a taken page.** A walk that went on from the first
page and took nothing there leaves the page it took above its start, and the
next walk begins above that page. Reason: a walk that began again at the
first page would take the lowest pages ahead of a page just above the old
start, which would then wait one job longer than before where the job is
full. A walk that passed the last page and had taken no page leaves `None`,
as before.

**An empty job does not go on in the same turn.** Where the walk passes the
last page with no request gathered and no hold ended, it stops, and the next
turn's walk begins at the first page, as before. Reason: an owner with one
busy page would otherwise start each write of that page one turn earlier,
and more and smaller writes would reach the store for the same entries. An
idle owner makes the scans it made before.

**A job that follows kept requests goes on as well.** Reason: the rule is the
same for it. A page that waits, that no flight holds and whose hold has
ended goes into the next job while that job has room, on whichever side of
the job's start it lies.

What this closes: the floor of sixteen INVALIDATEs in flight over 64 pages
under keys that count up, which the decision of this day on five cases of
the cache crate left as not met, is met. The change that takes that case's
`ignore` attribute and its row of `scripts/test-registry.json` out is a
commit of its own. The cases of the walk stand in
`crates/kestrike/src/host/duties_cover_lap_tests.rs`.

Limits: the longest wait of a page, counted in jobs, is the count of waiting
pages ahead of it in the walk's order over a job's most requests, rounded
up; before, the count above the start and the count below it were each
rounded up. The hold of a page that was thrown back, the request limit of a
job, the single request behind a job that no reply answered and the path of
sixteen waiting pages are read as before.
