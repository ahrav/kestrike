# 2027-01-02. Each withdrawal for a store regression pages, also where two stand one behind the other

The reference evaluator of the alarm catalog fires a row over `entries.withdrawal`
or `entries.watermark` where its run starts, and inside the run once more for each
further tenure whose entry reads `entries.withdrawal` `regression`. The rule is
`Rule::withdrawn` in `crates/kestrike/src/failover/report/alarm_tests/mod.rs`.

**Why.** The catalog's record says that an entry withdrawn for a store regression
pages once for that withdrawal, under each of the six watermark labels. The
evaluator gave one page for two owners that withdrew in two adjacent reports, and
a case asked for that. The record's words stay, and the evaluator and the case
give way: with no page of its own, the second owner's withdrawal reaches nobody.

**What a reader of the counts sees.** No count falls. Two rise, each on the row
that the record names for the watermark label:

- Two withdrawn tenures in adjacent reports page twice, where they paged once.
- A withdrawal pages also where a serving entry directly ahead of it already
  raised `store-regression` or `store-instance-change` by the client's alarm. So
  one owner can bring two pages of such a row, its alarm and then its withdrawal.
  The record promises a page to the withdrawal, and the first one came ahead of it.

**What stays.** A run ends as before, at a report that leaves the entry out or
that reads another value, and the next match starts a run and pages. So one
withdrawal can still page again behind such a report. The census of the catalog
holds every row without a rule of its own to that count.

**Why a set of tenures and not the last one alone.** A row over the ended exit
keeps the exit of its last firing. A report of an earlier withdrawal can arrive
behind the next owner's, and with the last tenure alone it would page again. The
series already holds a set of tenures for the rows that fire once a tenure, and
the rule uses that set.
