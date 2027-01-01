# 2027-01-01. The rows of a workload file hold where a run starts and at a seal, and no push is held to them

A workload file, `workload-<name>.json` under
`verification/measurement/targets/`, lists files of the repository under
`inputs`, each row a path and the SHA-256 of that file. For every device
kind, each row holds at each commit on which a counted or a measured run
starts, and at the commit of each seal. The act that starts such a run
and the act of a seal each run

    bash scripts/tool.sh workload-inputs --commit COMMIT FILE

over the file that the run or the seal uses, with the full id of that
commit, and start or seal nothing above its status 0. Status 1 comes with
one line for each row whose file holds another digest or is absent. Status
2 is no judgment: the tool refused the call or an input, could not read
one, or could not write its lines. Between two seals a row may stand off
its file, and no check at a push holds the rows of a workload file to the
tree.

Reason: a list of rows is true at a seal and can drift with each change of
a listed file that lands, so a check of the pushed tip would refuse pushes
for rows that they did not touch, and would guard no run. A run needs a
list that is true at the commit it runs on, and that commit is known when
the run starts.

No start of a run in the repository's own programs reads a row against
its file today, for any kind. The measuring tools check the form of the
rows, take the SHA-256 of the workload file as a whole into what they
write, and hold no row to its file. No lane and no hook row starts
`workload-inputs`. So the call belongs to the act that starts the run,
whoever or whatever makes it.

This replaces no decision. It keeps the entry of 2026-12-24 in
[Decisions](../DECISIONS.md) on the tool `workload-inputs`, which has a
seal checked with `--commit`, and adds the start of a run.

Limits: a push can leave a row off its file, and no program of the
repository refuses a start for it. The tool says nothing of a file that
no row names.
