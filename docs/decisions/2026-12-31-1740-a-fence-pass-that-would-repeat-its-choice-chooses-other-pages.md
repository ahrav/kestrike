# 2026-12-31. A fence pass that could repeat a choice that fenced nothing chooses the pages behind it

A pass of a tenure's fence (`Fencing::fenced` of
`crates/kestrike/src/storage/cache/coverage.rs`) chooses its pages from a
place of an order on, and round it. The order is the unfenced pages in page
order, and under the reading of every unfenced page the pages the pass read,
those of format 1 ahead of the others. The place is the first page until a
pass stalls: it left pages out of its choice, fenced none of the pages it
chose and left the page limit as it was. The next pass could choose the same
pages, so its choice begins behind the last page the stalled pass chose in
the order. The place is a page, kept as its format group and its number, so
it names the same page whichever pages a later pass reads and whichever
pages are fenced meanwhile.

The place returns to the first page in two cases.

- Where the reading of every unfenced page begins or ends. The order changes
  there, and a place of the one order names no page of the other.
- Behind a pass under that reading that fenced a page. A page of format 1
  holds every pass to a read of every unfenced page, so the pages of that
  format that the next pass reads come first again. The price is no fixed
  count of passes: while the store still throttles such pages, each gain
  is followed by the passes that offer them, each a read of every unfenced
  page. A page of that format whose read returned no value is not among
  the pages a pass chooses from. The case
  `behind_each_gain_under_the_whole_read_the_format_1_pages_a_pass_read_come_first_again`
  holds one such history: two throttled pages of format 1, and three
  passes that offer them behind each gain.

Behind every other pass the place stands: behind a pass that narrowed or
widened the limit, and outside the reading of every unfenced page behind a
pass that fenced a page. The module's text states the rule as FENCE-TURN,
and the record
`a-page-job-and-a-fence-reach-the-store-sixteen-requests-a-call` of
`verification/obligations.json` holds it with its history.

Reason: a narrowed pass chose the lowest unfenced pages, or under the
reading of every unfenced page the first pages it read, those of format 1
ahead of the others. A store
that kept throttling the write of the lowest such page, and would have taken
another, was offered that page alone until thirty seconds had passed with no
page gained, and the start ended unresolved. No start of the shard ended
while the throttle on the one page lasted.

The place names which unfenced pages a pass offers and builds no write.
Each fence write stays conditioned on the version its own pass read. Outside
the reading of every unfenced page a pass carries no more pages than the
limit. Under it a pass carries every unfenced page, and the limit bounds the
pages it writes. Every pass writes no more than its width, which the page
limit caps and, under that reading, the store calls left behind the pass's
reads. The reads, each page's check and the hold of a pass that read a page
of format 1 stand ahead of the choice, and a start ends fenced only with
every page fenced.

## What the round costs

A page's turn comes round only while the fence starts passes, and a round
can take more passes than the shard has unfenced pages. The place is a
format group and a page number. A page that a throttled write stored in
format 2, with no success acknowledged, changes its group: it is offered
again where its new place lies, ahead of a page behind it that has had no
turn. The loop keeps no list of the pages a round has offered. Such a list
would be a second mechanism for a history that needs a store that throttles
and commits page after page, and the page that comes again is one whose
write has committed. The case
`a_page_whose_throttled_write_committed_takes_a_second_turn_inside_a_round`
holds it. So a
page that lies more passes behind the place than thirty seconds hold with no
page gained is not offered again in that start. A start can therefore end
unresolved that ended fenced while every pass offered the lowest pages. Of
2,400 pages at 10 ms a store call whose page 0 the store takes from 20 s on
and whose other pages from 35 s on, the fence offers pages 0 to 1,285 once
each behind its first pass and ends unresolved at 30 s; a loop that offered
the lowest page in every pass fenced page 0 at 20 s and ended fenced. The
case `a_round_longer_than_the_span_ends_the_start_before_a_page_s_second_turn`
holds that history.

This is accepted, and no code bounds the round. Any fixed order loses some
history to another. The order of the lowest pages never offers a page behind
a lowest page that stays throttled, which is the fault this decision cures.
The round reaches every page a pass reads, where no page changes its
group. The history that pays is a
throttle that frees one page early and the others only behind the span.
Where every store call takes the same time, a throttle that lifts for a
shard's pages together pays nothing; where calls differ in length, the
round and the order of the lowest pages offer a page at different instants,
and either can miss the instant the throttle lifts.

## Forms weighed and not kept

- A cursor that moves behind each pass, whether or not its writes commit,
  and a place that moves behind every pass that left pages out and fenced
  none, whatever the limit behind it. At a store that takes single writes
  alone a pass of two pages is throttled for its size, and the pass of one
  page behind it commits. Either form walks past the two pages: of five
  pages it offers page 3 behind the throttled call of pages 1 and 2. Over
  a shard whose first page alone stands in format 1 it walks past that
  page in the same way and leaves it to the end of a round, and until then
  each pass reads every unfenced page. The cases
  `a_gain_and_a_narrowed_limit_leave_the_choice_where_it_began` and
  `a_gain_under_the_whole_read_offers_a_stalled_format_1_page_again_first`
  hold the two histories. Behind a pass that fenced none, a narrower limit
  asks a part of that pass's pages again, so the place stands behind it.
- A place kept as a count of the pages that stalled passes chose. Under the
  reading of every unfenced page the count is a rank among the pages a pass
  read, and that list changes with the reads: over four pages of which a
  pass reads pages 1 and 2 and the next pages 2 and 3, by turns, the rank
  names page 1 and page 3 and never page 2, which every pass read. In page
  order a page fenced below the place moves every page behind it one rank
  down, so the count names another page than the one behind the last choice.
  The cases `a_page_read_in_every_pass_gets_its_turn_whichever_other_pages_a_pass_reads`
  and `a_gain_behind_a_full_round_leaves_the_choice_behind_the_last_stalled_page`
  hold the two histories.
- A place that stands behind a gain under the reading of every unfenced
  page. One throttled write of a page of format 1 then leaves that page to
  the end of the round, and every pass until then reads every unfenced
  page. The case
  `a_gain_under_the_whole_read_offers_a_stalled_format_1_page_again_first`
  holds it: five pages read 5, 5, 5, 4, 4, 2, 1, 2, 1 and 1 at a time, where
  this form reads 5, 5, 5, 4, 4, 3, 3, 2, 2 and 1.
- A place kept where the reading of every unfenced page begins. A pass that
  the hold of format 1 kept from writing chose nothing, and a place taken in
  page order names no page of the other order: the first writing pass under
  that reading then offers another page than the page of format 1. The case
  `the_first_writing_pass_of_a_whole_read_offers_the_format_1_page_behind_a_held_pass`
  holds it.
- A place that moves among the pages of format 1 alone. Over a shard of
  both formats whose one page of format 1 is throttled it offers that page
  in every pass.
- A set of the pages the last pass chose, left out of the next choice. Of
  three throttled pages it offers the first and the second in turn and
  never the third.

## What the rule leaves

A start whose limit changes in every pass. No pass then stalls at a limit
that stands, and each choice begins where the last did. Two histories do it.

- Chosen writes that end by turns with no known outcome and throttled. The
  limit doubles behind the one pass and narrows behind the next. A pass with
  a write of no known outcome is charged to the start's budget of store
  calls, four passes over every page, so such passes end the alternation
  once the budget is spent. The throttled passes between them are charged
  nothing, and the calls they send stand outside that count. At a store with
  a clock the span and the limit of 600 s can end the start earlier.
- Under the reading of every unfenced page, a write that failed its
  condition. It is an answered write and sets the limit to every page, with
  no page gained, and the first pass under that reading sets the limit to
  every page where no write of the start was held before it. Where the
  store then throttles the wider call whole, the limit goes between one
  page and every page, and a page the store would take alone is not offered
  alone while that lasts.

With throttled writes, reads that returned no value and failed conditions
alone, a start at a store with a clock that carries by the page limit cannot
widen the limit without a page gained. The limit narrows or stands, so in
the end it stands, and the place moves.
