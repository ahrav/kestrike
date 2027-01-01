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
ahead of the others. At a width of one page it offered the lowest such page
in every pass, also where the store kept throttling that page's write and
would have taken another. In the case
`a_narrowed_pass_that_gained_nothing_leaves_the_next_pass_to_the_page_it_left_out`
of `crates/kestrike/src/failover/fencing_tests.rs`, where the other cases
named here stand, the store throttles the writes of two pages for 35 s and
for 15 s. Over that loop the case's start ends unresolved at page 0, as the
record's `no_control` reports; the fence now writes page 1 at 15.004 s and
page 0 at 35.016 s and ends fenced.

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
format group and a page number. A page that was of format 1 and that a
later pass reads in format 2 stands in the other group: it can be offered
again where its new place lies, ahead of a page behind it that has had no
turn. The tenure's own throttled write that committed is one way to such an
offer, and the case
`a_page_whose_throttled_write_committed_takes_a_second_turn_inside_a_round`
holds it; a fence write of an earlier tenure that commits between two
passes is another. The loop keeps no list of the pages a round has offered:
such a list would be a second mechanism beside the place.

The span can end a start ahead of a page's turn, so a start can end
unresolved that ended fenced while every pass offered the lowest pages. In
the case
`a_round_longer_than_the_span_ends_the_start_before_a_page_s_second_turn`,
2,400 pages at 10 ms a store call whose page 0 the store takes from 20 s on
and whose other pages from 35 s on, the fence offers pages 0 to 1,285 once
each behind the first full pass and ends unresolved at 30.007 s with page 0
unfenced. A loop that offered the lowest page in every pass offers page 0
in each pass behind the first until page 0 is fenced; over that loop the
case's start ends fenced, as the record's `no_control` reports.

This is accepted, and no code bounds the round. At a width of one page the
order of the lowest pages offers the lowest unfenced page in every pass,
which is the fault this decision cures. A page that stays among the pages
every pass chooses from gets its turn while stalled passes keep moving the
place, and a page that only some passes read can be passed over for a whole
round: in the case
`a_page_read_in_every_pass_gets_its_turn_whichever_other_pages_a_pass_reads`,
page 2, which every pass reads, is offered in every second pass, and page
3, which every second pass reads, in none of the 126 passes that offer
pages 1 and 2 in turn.

One time for every call does not make the round and the order of the lowest
pages end alike under a throttle of the whole shard: a throttled write that
commits changes the pages the two orders read, and so the calls of their
passes. In the case
`a_throttle_that_lifts_for_every_page_together_can_still_end_the_start_unresolved`,
seventeen pages at 65 ms a call, page 0 alone of format 1, every write
throttled until 29.990 s and taken from then on, and the write of one page
that begins at 587 ms committed under its throttled reply, the round
begins its last write at 29.987 s and ends unresolved at 30.053 s. The
case's text derives that the order of the lowest pages begins a write of
page 0 at 29.996 s, and the case asks its store at both instants: the
first write is throttled and the second taken. Over that order the case's
start ends fenced, as the record's `no_control` reports. Every page of the
case is offered again in each round of seventeen passes: the start misses
a write behind the lift, and no page misses a second turn. That price is
accepted with the round.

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
  hold the two histories. A changed limit can change the pages the next
  pass chooses: in the first of those cases the narrower pass asks one of
  the stalled pass's two pages again and commits it. So the place stands
  behind a changed limit.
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
