# 2026-12-31. A fence pass that would repeat a choice that fenced nothing chooses the pages behind it

A pass of a tenure's fence (`Fencing::fenced` of
`crates/kestrike/src/storage/cache/coverage.rs`) chooses its pages from a
place of an order on, and round it. The order is the unfenced pages in page
order, and under the reading of every unfenced page the pages the pass read,
those of format 1 ahead of the others. The place is the first page until a
pass that left pages out of its choice fences none of the pages it chose and
leaves the page limit as it was: the next pass would choose the same pages,
so the place moves behind them. Behind a pass that narrowed or widened the
limit, or fenced a page, the place stands. The module's text states the rule
as FENCE-TURN, and the record
`a-page-job-and-a-fence-reach-the-store-sixteen-requests-a-call` of
`verification/obligations.json` holds it with its history.

Reason: a narrowed pass chose the lowest unfenced pages, or under the
reading of every unfenced page the first pages of format 1 it read. A store
that kept throttling the write of the lowest such page, and would have taken
another, was offered that page alone until thirty seconds had passed with no
page gained, and the start ended unresolved. No start of the shard ended
while the throttle on the one page lasted.

The place names which unfenced pages a pass offers and builds no write.
Each fence write stays conditioned on the version its own pass read, a pass
carries no more pages than the limit and writes no more than its width, the
reads, each page's check and the hold of a pass that read a page of format 1
stand ahead of the choice, and a start ends fenced only with every page
fenced.

Three forms were weighed and not built.

- A cursor that moves behind each pass, whether or not its writes commit,
  and a place that moves behind every pass that left pages out and fenced
  none, whatever the limit behind it. At a store that takes single writes
  alone a pass of two pages is throttled for its size, and the pass of one
  page behind it commits. Either form walks past the two pages. Over a shard
  whose first pages alone stand in format 1 it then keeps the reading of
  every unfenced page standing long past the pass that fenced the last such
  page, each pass a read of every unfenced page. The case
  `a_start_under_the_whole_read_begins_no_pass_behind_its_limit` holds that
  history, and under the second form it ends unresolved at page 1 where it
  ends at page 41. A narrower limit asks a part of the pass's pages again,
  so the place stands behind it.
- A place that moves among the pages of format 1 alone. Over a shard of
  both formats whose one page of format 1 is throttled it offers that page
  in every pass.
- A set of the pages the last pass chose, left out of the next choice. Of
  three throttled pages it offers the first and the second in turn and
  never the third.

What the rule leaves: a start whose chosen writes end by turns with no
known outcome and throttled. The limit then doubles behind the one pass and
narrows behind the next, it never stands, and the passes offer the same
lowest pages again. A write with no known outcome spends the start's store
calls, four passes over every page, so such a start ends inside that count
as it did. With throttled writes, reads that returned no value and failed
conditions alone the limit cannot widen without a page gained, so it stands
within a few passes and the place moves.
