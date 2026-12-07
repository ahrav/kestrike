Judge the score of a plant run against the checkout, the store and the records the proof reruns wrote.

options:
  -h, --help          show this help and exit
  --score PATH        the score the run wrote
  --work DIR          the run's work directory, which the run names in the first line of its
                      standard error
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
  record in the store (`lib` for a record without a target), and whose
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
and the `campaign` digest, and one line a plant.

Exit 0: the score is credited; nothing is printed. Exit 1: it is not; one line
on standard output gives every reason, joined by `; `. Exit 2: no judgment: a
command line the judge refuses, a checkout or a store the run's checks refuse,
a score that cannot be read or lacks a member the judgment reads, or a summary
that cannot be written; standard error gives the reason, standard output
nothing, and the summary stays as it was unless its own write failed. The
judge runs on Linux alone.
