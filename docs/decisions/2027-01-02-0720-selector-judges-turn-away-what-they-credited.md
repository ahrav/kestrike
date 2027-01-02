# 2027-01-02. The selector's judges turn away runs that they credited, and hold a line that counts to the test that printed it

The judges of `crates/kestrike-tools/src/selector/` refuse each of these
runs, which they credited before:

- under `select-tests sections`, a run whose `--positive` test or whose
  `--filter` prefix is met only by a passing line outside the sections the
  tool reads;
- for the row `fleet-cycles`, a composed line whose five kinds that hand a
  host's shards over and whose released volume losses together pass six
  rounds a run, and one whose kinds crash another count of hosts than the
  totals line counts, or whose totals line holds no one count of crashes;
- for the row `fleet-scenarios`, a digest row with a blank at either end or
  with a leading zero in its label or root, and a process's rows out of the
  members' order;
- for a row of several tests, a line that a rule of the row takes and that,
  by the row's `printed`, another test prints, no test prints or more than
  one test prints.

`select-tests check` refuses a row of several tests without `printed`, a
stored sample line without exactly one printer, and a sample line whose
search passes the matcher's bound of steps. The member expression of the
`fleet-scenarios` row is the text that the row's tables give, one form for
each group of `judged` and each entry of `hostile`.

Reason: each such run is one that the worker's own draw or comparison turns
back, or one in which a line counted for a test that did not print it. A
judge that credits it gives a row credit that no passing run of its lane
earns.

Two changes of the `fleet-scenarios` judge that stand on `main` since
1 January 2027 had no entry, and this one records them: a run line names
the situations its run reached, and the judge holds those names to the row's
table for the line's own scenario and holds the situations line to the count
of the places in which the run lines name each situation; and the judge
reads each line from the one of the row's two tests that prints it. Since
that day it refuses what it credited before: two runs that exchange the
situations they reached at equal counts, each by the names its scenario does
not require, and a line of a kind the judge reads in the output of the test
that does not print it. Reason: a run line that held its two counts and no
names let a run that reached another scenario's situations stand for one
that reached its own, and the joined lines of the two tests let a line count
whichever of them printed it. A stored run of the lane from before that
change holds its counts without the names: the judge reads no run line in
it, it earns no credit now, and no stored record is rewritten for it.

Limits. The judge compares a digest row as the selector's reader gives it,
with a terminal's colour sequences taken out and the run split at each line
boundary the reader knows, and not as the worker's comparison reads it. The
second case of the pinned runs compares the two fresh processes with the
digests it computes itself, and not with the lines the report case printed;
the row credits both cases' lines and repeats no comparison. The filters of
the ThreadSanitizer step are met over the asked sections together, and
`--lib` reads each section in the library's form. The judge does not see how
the rounds of a composed line split among the kinds inside its bounds. The
recording of the row judges keeps a passing run whose crashes the second rule
refuses: the cases read its one closing line with the count its rounds
define, and one case judges the pair as it stands.
