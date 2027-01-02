# 2027-01-02. Each withdrawal for a store regression pages, and pages once

The reference evaluator of the alarm catalog reads two kinds of entry under a row
over `entries.withdrawal` or `entries.watermark`. An entry whose
`entries.withdrawal` reads `regression` fires the row once for its tenure,
whatever reports stand between. Every other entry fires the row where its run
starts. The rule is `Rule::withdrawn` in
`crates/kestrike/src/failover/report/alarm_tests/mod.rs`.

**Why.** The catalog's record says that an entry withdrawn for a store regression
pages once for that withdrawal, under each of the six watermark labels. The
evaluator gave one page for two owners that withdrew in two adjacent reports, and
two pages for one withdrawal that a report between left out. The record's words
stay, and the evaluator and the case that asked for the first count give way.
With no page of its own, the second owner's withdrawal reaches nobody, and a
second page for one withdrawal reads as a second owner's.

**What a reader of the counts sees.** Each count moves on the row that the record
names for the watermark label:

- Two withdrawn tenures in adjacent reports page twice, where they paged once.
- A withdrawal pages also where a serving entry directly ahead of it already
  raised `store-regression` or `store-instance-change` by the client's alarm. So
  one owner can bring two pages of such a row, its alarm and then its withdrawal.
  The record promises a page to the withdrawal, and the first one came ahead of it.
- One withdrawal pages once, where it paged again behind each report that left
  the entry out or read another value there. A person whose reports show the same
  tenure again is called once for that withdrawal, also where the first call was
  missed. The reports that show the entry still read its tenure, its withdrawal
  and its watermark.

**What stays.** An entry that serves under the client's alarm, leaves and comes
back pages at each start of its run. A run that opens on a withdrawal that has
paged raises nothing, so its start stays for a serving entry behind it: the
withdrawal's silence takes no page from the next owner's alarm. The page comes at
the report of that serving entry, one report or more behind the withdrawal's.

**The census of the catalog gives way at this row.** Three readers of three makers
ruled on 2027-01-02 that the older clause stands in every history. The census
record gave every row without a rule of its own two firings over a hold that
returns, and so contradicted that clause at this one history. It now counts once a
tenure where a row over `entries.withdrawal` or `entries.watermark` is fired by its
control on an entry withdrawn for a store regression. It reads that from the row's
signal and the control's entry and from no row's or control's name, since
`withdrawn-unverified` and `hold-no-holder-serving` read the same field and keep
their two firings. A withdrawn entry that stands beside another signal changes no
count.

**The catalog's record names the exception.** It also says that a row with no
`again` member fires again behind one clear record. That stays the default, and the
withdrawal now stands beside it as an exception, with the rows that fire once a
tenure or once an ended exit.

**A page here is a firing of the reference evaluator.** What reaches a phone can
repeat one firing, and two evaluations started apart each fire for one withdrawal.
So step G1 of `docs/runbooks/failover/RB-route-store.md` asks for the reports of
the two firings and for two tenures in them before it takes a second page for a
second withdrawal.

**Why a set of tenures and not the last one alone.** A row over the ended exit
keeps the exit of its last firing. A report of an earlier withdrawal can arrive
behind the next owner's, and with the last tenure alone it would page again. The
series already holds a set of tenures for the rows that fire once a tenure, and
the rule uses that set.
