Judge the score of a plant run against the checkout, the store and the records the proof reruns wrote.

options:
  -h, --help          show this help and exit
  --score PATH        the score the run wrote
  --work DIR          the run's work directory, which the run names on its standard error in
                      its line `work: DIR`; an empty value is a run that named none
  --runner-exit CODE  the run's exit code
  --workers N         the run's workers, for the summary
  --summary PATH      a file that takes the judgment's heading and one line a plant, appended
  --plant ID          a plant the run selected; repeatable, and none selects the whole store

The judge runs from the checkout the run judged. It reads the checkout's `HEAD`,
the store's records as the run reads them, the score as JSON with no repeated
member, and, for each plant whose record in the score holds the proof's two
exits, the record `artifact.json` that the head's `scripts/reproduce-test.py`
wrote for each of the two reruns under `<work>/proof/artifacts/`.

A score is credited when:

- it names the checkout's `HEAD` as its commit;
- it holds exactly the selected plants, a plant named twice counting once, or
  the whole store where none is selected;
- each plant's `proof_exits` are 0 on the head and 1 on the plant;
- each plant's `proof_logs` name, for the head and for the plant, a path
  `proof/artifacts/<label>/<run>/artifact.json` and a SHA-256, where the label
  is `head-<n>` on the head's side and `plant-<id>` on the plant's; the file
  at that path under `--work`, opened once, is a regular file of at most 16 MiB
  whose bytes have that SHA-256; and those bytes are a JSON object with no
  repeated member whose `exit` is the side's exit in `proof_exits`, whose
  `test_id` and `target` are the proof and the test target of the plant's
  record in the store (`lib` for a record without a target), whose `package`
  is `kestrike`, the package the run reruns every proof in, and whose
  `revision` is the score's commit;
- each plant is `caught`, or `missed` with the `miss_cause` its record in the
  store declares;
- the run exited 0.

What a credit holds: the two exits the score states for a plant are the exits
the helper recorded for the reruns of that plant's proof in this run, so a run
that sums its reruns up wrongly, names a record of another rerun or loses a
record is not credited. What it does not hold: the run writes those records'
names and digests into the score itself, and its children write the records, so
a run that writes false records is credited.

With `--summary` the judge appends a heading, `### Plants: credited, K of N
caught, M missed with their declared cause (runner exit 0)` or `### Plants:
red (runner exit CODE)`, the score's sentence with the selection, the workers
and the `campaign` digest, and one line a plant. In a summary line and in the
line of reasons, a code point of a value the score or a record holds that
the Unicode 13.0 data assigns and marks nonprintable (a control character, a
line break among them, a format character, a private-use code point, a line
or paragraph separator, or a space separator from U+00A0 up) is written as
its escape, `\t`, `\n`, `\r`, `\xXX`, `\uXXXX` or `\UXXXXXXXX`, so each stays
one line. A code point that Unicode 13.0 leaves unassigned, such as U+0378,
is written as it stands, and so are a backslash and a quote. The
line of reasons writes a lone surrogate as `\udXXX`, `\u` and its four
hexadecimal digits.

Exit 0: the score is credited; nothing is printed. Exit 1: it is not; one line
on standard output gives every reason, joined by `; `. A plant whose record in
the score holds no `proof_logs`, and a miss whose record holds no `miss_cause`,
are judged so, and a run that named no work directory is refused with one
reason of its own. Exit 2: no judgment: a
command line the judge refuses, a checkout or a store the run's checks refuse,
a score that cannot be read, that is no JSON object with unique members,
that lacks `commit`, `sentence`, `settings` with `campaign_sha256`, `plants`,
or a plant's `id`, `result`, `reason` or `proof_exits`, that holds one of them
as another kind of value than the judge reads (`commit`, `sentence` and a
plant's `id`, `result` and `reason` are strings, `settings` is an object and
`plants` is a list of objects, so a `reason` that is null gives exit 2, and so
do `plants` that are no list of objects; `campaign_sha256` and `proof_exits`
are read whatever their kind), or that holds a lone surrogate in a text the
summary takes as it stands (`sentence`, `settings.campaign_sha256`, a plant's
`id`, `result` or `reason`, a `proof_exits` that is a string, or the `cause`
of a miss's `miss_cause`), which the summary's UTF-8 cannot hold, or a summary
that cannot be written; standard error gives the reason, for a lone surrogate
as `the score holds a lone surrogate in` and the member, such as
`plants[0].reason`, standard output nothing, and the summary stays as it was
unless its own write failed. The judge reads a score nested up to 1,000
levels and gives no judgment for a deeper one; the Python text this judge
replaced ended near 995 levels under Python 3.9, so a score with a member
nested between the two is judged here. The judge reads its arguments by
their bytes whatever the locale, and it takes an integer of at most 4,300
digits whatever the caller sets in `PYTHONINTMAXSTRDIGITS`. The
judge reads the score whole, as the file of the run it judges. The lane
`plants` takes `--work` from the text of the run's `work: ` line, so a work
directory whose path holds a line feed or bytes outside UTF-8 reaches the
judge altered: the judge reads no record there and the run is not credited.
The judge's call of the launcher stands outside the runner's deadline in the
lane: it runs the launcher's probe of the pinned compiler and, where the
binary is stale, its build. Beyond its own work it waits only on Cargo's
locks: a build that another process holds in
the same checkout, or the package cache lock, which a process in any checkout
can hold. The
judge runs on Linux alone.
