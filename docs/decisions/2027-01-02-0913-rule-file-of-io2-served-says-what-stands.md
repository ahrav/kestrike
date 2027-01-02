# 2027-01-02. Two sentences of the rule file of `io2-served` say what the tree holds; no number, gate or form of a run changes

Two sentences of
`verification/measurement/targets/value-rules-io2-served.md` were untrue
of `main`. Each is written anew, and the row of
`workload-io2-served.json` that names the rule file takes the file's new
SHA-256.

The first gave the rules of the kinds `ebs`, `nvme` and `hdd` to
`value-rules.md` and `value-rules-raw.md`. Since commit `98c4ec211cc0`
the second workload of `ebs` has rules in `value-rules-ebs-full.md`, and
since `673b426a4d0a` the rows of `ebs` judged beside the start commit
have rules in `value-rules-paired.md`. The sentence now says that the two
files apply to the three kinds as scoped there, and that neither their
rules nor the workload- or row-specific rules of those kinds bind a row
of `io2-served`.

The second said that the raw volume's case reads no counter of an
exceeded limit around a rate part. Since commit `b69dcc58a363` the case
reads the volume's statistics page ahead of each part and behind it. The
sentence now says that the case took no such reading at the tip the rule
file names. For a run of record it asks what the file's item on the
provisioned limit asks: the page writer and reader specified there, each
part's opening and closing reading or its explicit failure state, and no
attribution from a missing or unusable pair.

No number, no gate and no form of a run or of its record changes. Neither
sentence admits a run, a record or a judgment that the former one
refused. This adds to the entry of 2026-12-20 under "What is committed"
in [Decisions](../DECISIONS.md) that opens
"`verification/measurement/targets/` holds the three files of the device
kind `io2-served`"; that entry stays as it is.

Reason: the rule file says that where a program and a sentence of it
differ, no seal is made, and a reader holds a run of record to the file's
words.
