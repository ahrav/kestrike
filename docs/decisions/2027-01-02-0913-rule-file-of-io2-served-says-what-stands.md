# 2027-01-02. Line 3 of the rule file of `io2-served` says what the tree holds on the rules of the three other kinds; no rule crosses into or out of a row of the kind

One sentence of line 3 of
`verification/measurement/targets/value-rules-io2-served.md` was untrue
of `main`. It is written anew, and the row of
`workload-io2-served.json` that names the rule file takes the file's new
SHA-256. Every other line of the rule file stays as it was.

The sentence gave the rules of the kinds `ebs`, `nvme` and `hdd` to
`value-rules.md` and `value-rules-raw.md`. Since commit `98c4ec211cc0`
the second workload of `ebs` has rules in `value-rules-ebs-full.md`, and
since `673b426a4d0a` the rows of `ebs` judged beside the start commit
have rules in `value-rules-paired.md`. The sentence now says that the two
files apply to the three kinds as scoped there, and that neither their
rules nor the workload- or row-specific rules of those kinds bind a row
of `io2-served`.

By the new sentence no rule crosses into a row of `io2-served` and none
crosses out of one. This adds to the entry of 2026-12-20 under "What is
committed" in [Decisions](../DECISIONS.md) that opens
"`verification/measurement/targets/` holds the three files of the device
kind `io2-served`"; that entry stays as it is.

Reason: since those two commits the former sentence no longer named
every file that holds rules of the three kinds, and the rule file is read
by its words.

Limits: a clause of line 53 of the rule file, on what the raw volume's
case reads around a rate part, is untrue of `main` since commit
`b69dcc58a363` and stays as it is, since a new wording of it changes what
the seal's comparison of program and file answers, and that is for three
judges.
